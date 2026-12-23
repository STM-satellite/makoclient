pub const PROTOCOL: i32 = 774;

pub mod chat_sign;
pub mod chunk;
pub mod command_sign;
pub mod configuration;
pub mod containers;
pub mod debug;
pub mod entities;
pub mod hud;
pub mod login;
pub mod metadata;
pub mod nbt;
pub mod play;
pub mod recipe_book;
pub mod record;
pub mod screens;
pub mod session;
pub mod slot;

pub use chat_sign::ChatKeys;
pub use session::{
    ConfigPackHandler, ConfiguredSession, ConnectOptions, GameProfile, PackHook, PackReplies,
    PlayEvent, PlaySender, PlaySession, SessionIo, SharedWriter, connect,
};

use crate::codec::{read_var_int, write_var_int};
use crate::error::{Error, Result};

/// Reads the VarInt length of an array whose elements each take at least
/// `min_bytes` bytes on the wire.
///
/// The protocol gives these arrays no limit of their own; the packet does. A
/// count the rest of the packet cannot hold is a lie and fails here, before
/// anything is allocated, so a hostile length cannot make us reserve memory.
pub(crate) fn read_count(r: &mut &[u8], min_bytes: usize) -> Result<usize> {
    let n = read_var_int(r)?;
    let n = usize::try_from(n).map_err(|_| Error::NegativeLength(i64::from(n)))?;
    let fits = r.len() / min_bytes.max(1);
    if n > fits {
        return Err(Error::TooManyEntries { len: n, max: fits });
    }
    Ok(n)
}

/// Writes an array length with no limit beyond what a VarInt holds.
pub(crate) fn write_count(out: &mut Vec<u8>, len: usize) -> Result<()> {
    let n = i32::try_from(len).map_err(|_| Error::TooManyEntries {
        len,
        max: i32::MAX as usize,
    })?;
    write_var_int(out, n);
    Ok(())
}

#[cfg(test)]
mod count_tests {
    use super::*;

    #[test]
    fn count_fits_remaining_bytes() {
        let mut body = Vec::new();
        write_var_int(&mut body, 3);
        body.extend_from_slice(&[0; 6]);
        let mut s = body.as_slice();
        assert_eq!(read_count(&mut s, 2).unwrap(), 3);
    }

    #[test]
    fn lying_count_fails_before_allocating() {
        let mut body = Vec::new();
        write_var_int(&mut body, i32::MAX);
        body.extend_from_slice(&[0; 10]);
        let mut s = body.as_slice();
        assert!(matches!(
            read_count(&mut s, 1),
            Err(Error::TooManyEntries { len, max: 10 }) if len == i32::MAX as usize
        ));
        let mut body = Vec::new();
        write_var_int(&mut body, -1);
        let mut s = body.as_slice();
        assert!(matches!(
            read_count(&mut s, 1),
            Err(Error::NegativeLength(-1))
        ));
    }
}
