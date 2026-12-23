use std::ops::{Deref, Range};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const SPIN: Duration = Duration::from_micros(300);

#[derive(Default)]
pub struct Gate {
    pending: AtomicU32,
    lock: Mutex<()>,
    idle: Condvar,
    blocked_ns: AtomicU64,
}

impl Gate {
    pub fn begin(&self) {
        self.pending.fetch_add(1, Ordering::AcqRel);
    }

    pub fn finish(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.idle.notify_all();
    }

    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0
    }

    pub fn wait_idle(&self) -> bool {
        self.wait_below(1)
    }

    pub fn wait_below(&self, limit: u32) -> bool {
        if self.pending.load(Ordering::Acquire) < limit {
            return false;
        }
        let start = Instant::now();
        while start.elapsed() < SPIN {
            if self.pending.load(Ordering::Acquire) < limit {
                self.blocked_ns
                    .fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
                return false;
            }
            std::hint::spin_loop();
        }
        let mut guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        while self.pending.load(Ordering::Acquire) >= limit {
            guard = self
                .idle
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(guard);
        self.blocked_ns
            .fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        true
    }

    pub fn take_blocked(&self) -> Duration {
        Duration::from_nanos(self.blocked_ns.swap(0, Ordering::Relaxed))
    }
}

enum Write {
    Buffer {
        buffer: wgpu::Buffer,
        offset: wgpu::BufferAddress,
        bytes: Range<usize>,
    },
    OwnedBuffer {
        buffer: wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: Vec<u8>,
    },
    Shared {
        buffer: wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: SharedBytes,
    },
    Texture {
        texture: wgpu::Texture,
        mip_level: u32,
        origin: wgpu::Origin3d,
        aspect: wgpu::TextureAspect,
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
        bytes: Range<usize>,
    },
}

/// Bytes the caller keeps alive and unchanged until they are written, so they are not copied first.
pub type SharedBytes = Box<dyn AsRef<[u8]> + Send + Sync>;

const MAX_OWNED_SPARES: usize = 4;
/// Loading textures needs far more than a normal frame, so a larger buffer is freed after use.
const MAX_SPARE_BYTES: usize = 8 << 20;

#[derive(Default)]
pub struct Writes {
    bytes: Vec<u8>,
    writes: Vec<Write>,
    owned_spares: Vec<Vec<u8>>,
}

fn recycle_owned(spares: &mut Vec<Vec<u8>>, mut data: Vec<u8>) {
    data.clear();
    if spares.len() < MAX_OWNED_SPARES && data.capacity() <= MAX_SPARE_BYTES {
        spares.push(data);
    }
}

impl Writes {
    fn push_bytes(&mut self, data: &[u8]) -> Range<usize> {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(data);
        start..self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    /// Adds `other`'s writes after these, in their order.
    fn append(&mut self, mut other: Writes) {
        let base = self.bytes.len();
        self.bytes.extend_from_slice(&other.bytes);
        let moved = |bytes: Range<usize>| bytes.start + base..bytes.end + base;
        for write in other.writes.drain(..) {
            self.writes.push(match write {
                Write::Buffer {
                    buffer,
                    offset,
                    bytes,
                } => Write::Buffer {
                    buffer,
                    offset,
                    bytes: moved(bytes),
                },
                Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes,
                } => Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes: moved(bytes),
                },
                owned @ Write::OwnedBuffer { .. } => owned,
                shared @ Write::Shared { .. } => shared,
            });
        }
    }

    fn swap_owned(&mut self, data: &mut Vec<u8>) -> Vec<u8> {
        let spare = self.owned_spares.pop().unwrap_or_default();
        std::mem::replace(data, spare)
    }

    pub fn apply(&mut self, queue: &wgpu::Queue) {
        for write in self.writes.drain(..) {
            match write {
                Write::Buffer {
                    buffer,
                    offset,
                    bytes,
                } => queue.write_buffer(&buffer, offset, &self.bytes[bytes]),
                Write::OwnedBuffer {
                    buffer,
                    offset,
                    data,
                } => {
                    queue.write_buffer(&buffer, offset, &data);
                    recycle_owned(&mut self.owned_spares, data);
                }
                Write::Shared {
                    buffer,
                    offset,
                    data,
                } => queue.write_buffer(&buffer, offset, (*data).as_ref()),
                Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes,
                } => queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level,
                        origin,
                        aspect,
                    },
                    &self.bytes[bytes],
                    layout,
                    size,
                ),
            }
        }
        self.clear_bytes();
    }

    fn clear_bytes(&mut self) {
        self.bytes.clear();
        self.bytes.shrink_to(MAX_SPARE_BYTES);
    }
}

#[derive(Clone)]
pub struct GatedQueue {
    queue: wgpu::Queue,
    gate: Arc<Gate>,
    deferred: Arc<Mutex<Writes>>,
    defer: Arc<AtomicBool>,
}

impl GatedQueue {
    pub fn new(queue: wgpu::Queue, gate: Arc<Gate>) -> Self {
        Self {
            queue,
            gate,
            deferred: Arc::default(),
            defer: Arc::default(),
        }
    }

    pub fn gate(&self) -> &Arc<Gate> {
        &self.gate
    }

    pub fn raw(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn set_deferred(&self, defer: bool) {
        if !defer {
            self.flush_deferred();
        }
        self.defer.store(defer, Ordering::Release);
    }

    pub fn take_deferred(&self, spare: Writes) -> Writes {
        let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *deferred, spare)
    }

    /// A queue for work on another thread: it only records, so that thread never waits for the gate and nothing
    /// it writes reaches the GPU before [`GatedQueue::absorb`] hands it over.
    pub fn recording(&self) -> Self {
        let queue = Self::new(self.queue.clone(), self.gate.clone());
        queue.defer.store(true, Ordering::Release);
        queue
    }

    /// Writes what a [`GatedQueue::recording`] queue saved, as this queue writes anything.
    pub fn absorb(&self, recorded: &GatedQueue) {
        let writes = recorded.take_deferred(Writes::default());
        if writes.is_empty() {
            return;
        }
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            deferred.append(writes);
        } else {
            self.gate.wait_idle();
            let mut writes = writes;
            writes.apply(&self.queue);
        }
    }

    pub fn flush_deferred(&self) {
        let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
        deferred.apply(&self.queue);
    }

    pub fn write_buffer(&self, buffer: &wgpu::Buffer, offset: wgpu::BufferAddress, data: &[u8]) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            let bytes = deferred.push_bytes(data);
            deferred.writes.push(Write::Buffer {
                buffer: buffer.clone(),
                offset,
                bytes,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_buffer(buffer, offset, data);
    }

    pub fn write_buffer_shared(
        &self,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: SharedBytes,
    ) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            deferred.writes.push(Write::Shared {
                buffer: buffer.clone(),
                offset,
                data,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_buffer(buffer, offset, (*data).as_ref());
    }

    pub fn write_buffer_owned(
        &self,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: &mut Vec<u8>,
    ) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            let owned = deferred.swap_owned(data);
            deferred.writes.push(Write::OwnedBuffer {
                buffer: buffer.clone(),
                offset,
                data: owned,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_buffer(buffer, offset, data);
        data.clear();
    }

    pub fn write_texture(
        &self,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            let bytes = deferred.push_bytes(data);
            deferred.writes.push(Write::Texture {
                texture: texture.texture.clone(),
                mip_level: texture.mip_level,
                origin: texture.origin,
                aspect: texture.aspect,
                layout,
                size,
                bytes,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_texture(texture, data, layout, size);
    }
}

impl Deref for GatedQueue {
    type Target = wgpu::Queue;

    fn deref(&self) -> &wgpu::Queue {
        &self.queue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_below_returns_once_enough_jobs_finish() {
        let gate = Arc::new(Gate::default());
        assert!(!gate.busy());
        gate.begin();
        gate.begin();
        assert!(gate.busy());
        gate.wait_below(3);
        let worker = Arc::clone(&gate);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            worker.finish();
        });
        gate.wait_below(2);
        assert_eq!(gate.pending.load(Ordering::Acquire), 1);
        handle.join().unwrap();
        gate.finish();
        gate.wait_idle();
        assert!(!gate.busy());
    }

    #[test]
    fn owned_write_buffers_swap_and_recycle_with_cap() {
        let mut writes = Writes::default();
        let mut pending = Vec::new();
        for _ in 0..(MAX_OWNED_SPARES + 2) {
            let mut buf = Vec::with_capacity(128);
            buf.extend_from_slice(&[1, 2, 3, 4]);
            let owned = writes.swap_owned(&mut buf);
            assert!(buf.is_empty());
            assert_eq!(owned, [1, 2, 3, 4]);
            pending.push(owned);
        }
        for owned in pending {
            recycle_owned(&mut writes.owned_spares, owned);
        }
        assert_eq!(writes.owned_spares.len(), MAX_OWNED_SPARES);
        let mut fresh = Vec::new();
        let owned = writes.swap_owned(&mut fresh);
        assert!(owned.is_empty());
        assert!(fresh.capacity() >= 128);
        assert_eq!(writes.owned_spares.len(), MAX_OWNED_SPARES - 1);
    }

    #[test]
    fn a_large_upload_does_not_keep_its_memory() {
        let mut writes = Writes::default();
        writes.push_bytes(&vec![1; 1024]);
        let normal = writes.bytes.capacity();
        writes.clear_bytes();
        assert_eq!(writes.bytes.capacity(), normal);

        writes.push_bytes(&vec![1; MAX_SPARE_BYTES * 2]);
        writes.clear_bytes();
        assert!(writes.bytes.is_empty());
        assert!(writes.bytes.capacity() <= MAX_SPARE_BYTES);

        recycle_owned(&mut writes.owned_spares, vec![1; MAX_SPARE_BYTES * 2]);
        assert!(writes.owned_spares.is_empty());
    }
}
