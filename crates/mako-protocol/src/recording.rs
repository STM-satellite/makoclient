use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::codec::read_var_int;
use crate::frame::MAX_DECOMPRESSED_LEN;
use crate::packet::{PROTOCOL_VERSION, Packet};
use crate::play::serverbound::{Chat, PluginMessage, TabComplete, UpdateSign};

pub const MAGIC: [u8; 8] = *b"MAKOREC2";
pub const MAGIC_V1: [u8; 8] = *b"MAKOREC1";
const FLUSH_INTERVAL: Duration = Duration::from_millis(500);
const RECORD_HEADER_LEN: u64 = 9;

#[derive(Debug, thiserror::Error)]
pub enum RecordingError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("not a Mako packet recording")]
    BadMagic,
    #[error("recording is for protocol {0}, which this build cannot replay")]
    WrongProtocol(i32),
    #[error("packet of {0} bytes is not allowed in a recording")]
    BadLength(usize),
    #[error("unknown packet direction {0} in a recording")]
    BadDirection(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    ServerToClient,
    ClientToServer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub time_ms: u32,
    pub direction: Direction,
    pub payload: Vec<u8>,
}

enum Message {
    Record(Record),
    Finish,
}

pub struct Recorder {
    start: Instant,
    path: PathBuf,
    tx: Sender<Message>,
    worker: Option<JoinHandle<()>>,
}

impl Recorder {
    pub fn create(path: &Path) -> Result<Self, RecordingError> {
        Self::create_for(path, PROTOCOL_VERSION, u64::MAX)
    }

    pub fn create_for(path: &Path, protocol: i32, limit: u64) -> Result<Self, RecordingError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = BufWriter::new(File::create(path)?);
        out.write_all(&MAGIC)?;
        let mut encoder = ZlibEncoder::new(out, Compression::fast());
        encoder.write_all(&protocol.to_le_bytes())?;
        encoder.flush()?;
        let (tx, rx) = mpsc::channel::<Message>();
        let worker = std::thread::Builder::new()
            .name("mako-net-record".into())
            .spawn(move || write_loop(encoder, rx, limit))?;
        Ok(Self {
            start: Instant::now(),
            path: path.to_path_buf(),
            tx,
            worker: Some(worker),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sink(&self) -> RecordSink {
        RecordSink {
            start: self.start,
            tx: self.tx.clone(),
        }
    }

    pub fn record(&self, payload: &[u8]) {
        push(self.start, &self.tx, Direction::ServerToClient, payload);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Finish);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Clone)]
pub struct RecordSink {
    start: Instant,
    tx: Sender<Message>,
}

impl RecordSink {
    pub fn record(&self, direction: Direction, payload: &[u8]) {
        push(self.start, &self.tx, direction, payload);
    }

    pub fn record_outgoing(&self, payload: &[u8]) {
        if !is_private_outgoing(payload) {
            self.record(Direction::ClientToServer, payload);
        }
    }
}

fn push(start: Instant, tx: &Sender<Message>, direction: Direction, payload: &[u8]) {
    if payload.is_empty() || payload.len() > MAX_DECOMPRESSED_LEN {
        return;
    }
    let time_ms = u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX);
    let _ = tx.send(Message::Record(Record {
        time_ms,
        direction,
        payload: payload.to_vec(),
    }));
}

const TYPED_PLUGIN_CHANNELS: [&[u8]; 3] = [b"MC|BEdit", b"MC|BSign", b"MC|ItemName"];

fn plugin_channel(mut rest: &[u8]) -> Option<&[u8]> {
    let len = usize::try_from(read_var_int(&mut rest).ok()?).ok()?;
    rest.get(..len)
}

pub fn is_private_outgoing(payload: &[u8]) -> bool {
    let mut rest = payload;
    let Ok(id) = read_var_int(&mut rest) else {
        return true;
    };
    if id == PluginMessage::ID {
        return plugin_channel(rest).is_none_or(|channel| TYPED_PLUGIN_CHANNELS.contains(&channel));
    }
    [Chat::ID, TabComplete::ID, UpdateSign::ID].contains(&id)
}

fn write_loop(mut encoder: ZlibEncoder<BufWriter<File>>, rx: mpsc::Receiver<Message>, limit: u64) {
    let mut dirty = false;
    let mut written = 0u64;
    loop {
        match rx.recv_timeout(FLUSH_INTERVAL) {
            Ok(Message::Record(message)) => {
                written = written.saturating_add(RECORD_HEADER_LEN + message.payload.len() as u64);
                if written > limit {
                    break;
                }
                if write_record(&mut encoder, &message).is_err() {
                    return;
                }
                dirty = true;
            }
            Ok(Message::Finish) => break,
            Err(RecvTimeoutError::Timeout) => {
                if dirty {
                    if encoder.flush().is_err() {
                        return;
                    }
                    dirty = false;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Ok(mut out) = encoder.finish() {
        let _ = out.flush();
    }
}

pub fn write_record<W: Write>(out: &mut W, message: &Record) -> Result<(), RecordingError> {
    let payload = &message.payload;
    if payload.is_empty() || payload.len() > MAX_DECOMPRESSED_LEN {
        return Err(RecordingError::BadLength(payload.len()));
    }
    out.write_all(&message.time_ms.to_le_bytes())?;
    out.write_all(&[direction_byte(message.direction)])?;
    out.write_all(&(payload.len() as u32).to_le_bytes())?;
    out.write_all(payload)?;
    Ok(())
}

fn direction_byte(direction: Direction) -> u8 {
    match direction {
        Direction::ServerToClient => 0,
        Direction::ClientToServer => 1,
    }
}

fn direction_from_byte(byte: u8) -> Result<Direction, RecordingError> {
    match byte {
        0 => Ok(Direction::ServerToClient),
        1 => Ok(Direction::ClientToServer),
        other => Err(RecordingError::BadDirection(other)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Version {
    V1,
    V2,
}

impl Version {
    fn header_len(self) -> usize {
        match self {
            Self::V1 => 8,
            Self::V2 => 9,
        }
    }
}

pub struct RecordingReader<R: Read> {
    input: ZlibDecoder<R>,
    version: Version,
}

impl<R: Read> RecordingReader<R> {
    pub fn new(input: R) -> Result<Self, RecordingError> {
        Self::for_protocol(input, PROTOCOL_VERSION)
    }

    pub fn for_protocol(mut input: R, wanted: i32) -> Result<Self, RecordingError> {
        let mut magic = [0u8; MAGIC.len()];
        input
            .read_exact(&mut magic)
            .map_err(|_| RecordingError::BadMagic)?;
        let version = if magic == MAGIC {
            Version::V2
        } else if magic == MAGIC_V1 {
            Version::V1
        } else {
            return Err(RecordingError::BadMagic);
        };
        let mut input = ZlibDecoder::new(input);
        let mut protocol = [0u8; 4];
        input
            .read_exact(&mut protocol)
            .map_err(|_| RecordingError::BadMagic)?;
        let protocol = i32::from_le_bytes(protocol);
        if protocol != wanted {
            return Err(RecordingError::WrongProtocol(protocol));
        }
        Ok(Self { input, version })
    }

    pub fn next_record(&mut self) -> Result<Option<Record>, RecordingError> {
        let header_len = self.version.header_len();
        let mut buf = [0u8; 9];
        let header = &mut buf[..header_len];
        if read_full(&mut self.input, header)? < header_len {
            return Ok(None);
        }
        let time_ms = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let (direction, len) = match self.version {
            Version::V1 => (
                Direction::ServerToClient,
                u32::from_le_bytes([header[4], header[5], header[6], header[7]]),
            ),
            Version::V2 => (
                direction_from_byte(header[4])?,
                u32::from_le_bytes([header[5], header[6], header[7], header[8]]),
            ),
        };
        let len = len as usize;
        if len == 0 || len > MAX_DECOMPRESSED_LEN {
            return Err(RecordingError::BadLength(len));
        }
        let mut payload = Vec::new();
        let read = (&mut self.input).take(len as u64).read_to_end(&mut payload);
        match read {
            Ok(n) if n == len => Ok(Some(Record {
                time_ms,
                direction,
                payload,
            })),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

fn read_full<R: Read>(input: &mut R, buf: &mut [u8]) -> Result<usize, RecordingError> {
    let mut filled = 0;
    while filled < buf.len() {
        match input.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(filled)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mako-rec-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn read_all(path: &Path) -> Vec<Record> {
        let mut reader = RecordingReader::new(File::open(path).unwrap()).unwrap();
        let mut records = Vec::new();
        while let Some(record) = reader.next_record().unwrap() {
            records.push(record);
        }
        records
    }

    fn zlib_file(magic: &[u8], protocol: i32, body: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&protocol.to_le_bytes()).unwrap();
        encoder.write_all(body).unwrap();
        let mut file = magic.to_vec();
        file.extend(encoder.finish().unwrap());
        file
    }

    fn encode(records: &[Record]) -> Vec<u8> {
        let mut body = Vec::new();
        for record in records {
            write_record(&mut body, record).unwrap();
        }
        zlib_file(&MAGIC, PROTOCOL_VERSION, &body)
    }

    fn encode_v1(records: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (time_ms, payload) in records {
            body.extend(time_ms.to_le_bytes());
            body.extend((payload.len() as u32).to_le_bytes());
            body.extend(payload);
        }
        zlib_file(&MAGIC_V1, PROTOCOL_VERSION, &body)
    }

    fn sample() -> Vec<Record> {
        vec![
            Record {
                time_ms: 0,
                direction: Direction::ServerToClient,
                payload: vec![0x01, 1, 2, 3],
            },
            Record {
                time_ms: 20,
                direction: Direction::ClientToServer,
                payload: vec![0x03, 1],
            },
            Record {
                time_ms: 50,
                direction: Direction::ServerToClient,
                payload: vec![0x21; 70_000],
            },
            Record {
                time_ms: 51,
                direction: Direction::ClientToServer,
                payload: vec![0x00],
            },
        ]
    }

    #[test]
    fn records_round_trip_through_the_writer_thread() {
        let dir = scratch("roundtrip");
        let path = dir.join("nested").join("a.makorec");
        let recorder = Recorder::create(&path).unwrap();
        assert_eq!(recorder.path(), path);
        let sink = recorder.sink();
        recorder.record(&[0x01, 1, 2, 3]);
        sink.record(Direction::ClientToServer, &[0x03, 1]);
        sink.record_outgoing(&[0x01, b'h', b'i']);
        sink.record_outgoing(&[0x03, 1]);
        recorder.record(&[]);
        drop(recorder);
        sink.record(Direction::ServerToClient, &[0x21]);
        let records = read_all(&path);
        assert_eq!(
            records
                .iter()
                .map(|r| (r.direction, r.payload.clone()))
                .collect::<Vec<_>>(),
            vec![
                (Direction::ServerToClient, vec![0x01, 1, 2, 3]),
                (Direction::ClientToServer, vec![0x03, 1]),
                (Direction::ClientToServer, vec![0x03, 1]),
            ]
        );
        assert!(records.windows(2).all(|w| w[0].time_ms <= w[1].time_ms));
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..MAGIC.len()], &MAGIC);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_size_limit_stops_the_file_and_keeps_what_fits() {
        let dir = scratch("limit");
        let path = dir.join("a.makorec");
        let recorder = Recorder::create_for(&path, 774, 2 * (RECORD_HEADER_LEN + 4)).unwrap();
        for n in 0..5 {
            recorder.record(&[n, 1, 2, 3]);
        }
        drop(recorder);
        let mut reader = RecordingReader::for_protocol(File::open(&path).unwrap(), 774).unwrap();
        let mut kept = Vec::new();
        while let Some(record) = reader.next_record().unwrap() {
            kept.push(record.payload[0]);
        }
        assert_eq!(kept, vec![0, 1]);
        assert!(matches!(
            RecordingReader::new(File::open(&path).unwrap()),
            Err(RecordingError::WrongProtocol(774))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn records_in_both_directions_read_back_exactly() {
        let bytes = encode(&sample());
        let mut reader = RecordingReader::new(&bytes[..]).unwrap();
        for want in sample() {
            assert_eq!(reader.next_record().unwrap(), Some(want));
        }
        assert_eq!(reader.next_record().unwrap(), None);
    }

    #[test]
    fn version_one_files_still_read_as_server_packets() {
        let bytes = encode_v1(&[(0, vec![0x01, 1, 2, 3]), (50, vec![0x21; 3])]);
        let mut reader = RecordingReader::new(&bytes[..]).unwrap();
        assert_eq!(
            reader.next_record().unwrap(),
            Some(Record {
                time_ms: 0,
                direction: Direction::ServerToClient,
                payload: vec![0x01, 1, 2, 3],
            })
        );
        assert_eq!(
            reader.next_record().unwrap(),
            Some(Record {
                time_ms: 50,
                direction: Direction::ServerToClient,
                payload: vec![0x21; 3],
            })
        );
        assert_eq!(reader.next_record().unwrap(), None);
    }

    fn plugin_message(channel: &[u8]) -> Vec<u8> {
        let mut payload = vec![PluginMessage::ID as u8, channel.len() as u8];
        payload.extend_from_slice(channel);
        payload.extend_from_slice(&[1, 2, 3]);
        payload
    }

    #[test]
    fn typed_text_packets_are_never_recorded_from_the_client() {
        assert_eq!(Chat::ID, 0x01);
        assert_eq!(TabComplete::ID, 0x14);
        assert_eq!(UpdateSign::ID, 0x12);
        assert_eq!(PluginMessage::ID, 0x17);
        for id in [0x01u8, 0x12, 0x14] {
            assert!(is_private_outgoing(&[id, 9, 9]));
        }
        for channel in TYPED_PLUGIN_CHANNELS {
            assert!(is_private_outgoing(&plugin_message(channel)));
        }
        assert!(!is_private_outgoing(&plugin_message(b"MC|Brand")));
        assert!(!is_private_outgoing(&plugin_message(b"REGISTER")));
        assert!(is_private_outgoing(&[0x17, 9, b'a']));
        assert!(is_private_outgoing(&[]));
        assert!(!is_private_outgoing(&[0x00, 7]));
        assert!(!is_private_outgoing(&[0x03, 1]));
    }

    #[test]
    fn a_cut_off_file_ends_cleanly() {
        let bytes = encode(&sample());
        for cut in [bytes.len() - 1, bytes.len() / 2, MAGIC.len() + 8] {
            let Ok(mut reader) = RecordingReader::new(&bytes[..cut]) else {
                continue;
            };
            let mut count = 0;
            while let Ok(Some(_)) = reader.next_record() {
                count += 1;
            }
            assert!(count <= 4);
        }
    }

    #[test]
    fn foreign_and_hostile_files_are_refused() {
        assert!(matches!(
            RecordingReader::new(&b"nope"[..]),
            Err(RecordingError::BadMagic)
        ));
        assert!(matches!(
            RecordingReader::new(&b"NOTMAKO!rest"[..]),
            Err(RecordingError::BadMagic)
        ));
        let wrong = zlib_file(&MAGIC, 1, &[]);
        assert!(matches!(
            RecordingReader::new(&wrong[..]),
            Err(RecordingError::WrongProtocol(1))
        ));

        for len in [0u32, u32::MAX, MAX_DECOMPRESSED_LEN as u32 + 1] {
            let mut body = 0u32.to_le_bytes().to_vec();
            body.push(0);
            body.extend(len.to_le_bytes());
            let file = zlib_file(&MAGIC, PROTOCOL_VERSION, &body);
            let mut reader = RecordingReader::new(&file[..]).unwrap();
            assert!(matches!(
                reader.next_record(),
                Err(RecordingError::BadLength(_))
            ));
        }

        let mut body = 0u32.to_le_bytes().to_vec();
        body.push(7);
        body.extend(1u32.to_le_bytes());
        body.push(0);
        let file = zlib_file(&MAGIC, PROTOCOL_VERSION, &body);
        let mut reader = RecordingReader::new(&file[..]).unwrap();
        assert!(matches!(
            reader.next_record(),
            Err(RecordingError::BadDirection(7))
        ));
    }

    #[test]
    fn writing_an_empty_or_huge_packet_is_refused() {
        let mut sink = Vec::new();
        let empty = Record {
            time_ms: 0,
            direction: Direction::ServerToClient,
            payload: Vec::new(),
        };
        assert!(write_record(&mut sink, &empty).is_err());
        let huge = Record {
            time_ms: 0,
            direction: Direction::ClientToServer,
            payload: vec![0; MAX_DECOMPRESSED_LEN + 1],
        };
        assert!(write_record(&mut sink, &huge).is_err());
        assert!(sink.is_empty());
    }
}
