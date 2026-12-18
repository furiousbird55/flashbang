//! Bounded streaming I/O. Device policy and lifecycle live in flash.rs.
use std::io::{Read, Write};

pub(crate) const CHUNK: usize = 1024 * 1024;
pub(crate) const VERIFY_CHUNK: usize = 256 * 1024;

pub(crate) fn copy(
    mut source: impl Read,
    mut target: impl Write,
    size: u64,
    buffer: &mut [u8],
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    assert!(!buffer.is_empty());
    let mut done = 0;
    while done < size {
        let n = (size - done).min(buffer.len() as u64) as usize;
        source
            .read_exact(&mut buffer[..n])
            .map_err(|e| format!("Cannot read image at byte {done}: {e}"))?;
        target
            .write_all(&buffer[..n])
            .map_err(|e| format!("Cannot write at byte {done}: {e}"))?;
        done += n as u64;
        if done < size {
            progress(done);
        }
    }
    Ok(())
}

pub(crate) fn compare(
    mut source: impl Read,
    mut target: impl Read,
    size: u64,
    buffer: &mut [u8],
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    let (buffer, actual) = buffer.split_at_mut(buffer.len() / 2);
    assert!(!buffer.is_empty());
    let mut done = 0;
    while done < size {
        let n = (size - done).min(buffer.len() as u64) as usize;
        source
            .read_exact(&mut buffer[..n])
            .map_err(|e| format!("Cannot reread image at byte {done}: {e}"))?;
        target
            .read_exact(&mut actual[..n])
            .map_err(|e| format!("Cannot read target at byte {done}: {e}"))?;
        if buffer[..n] != actual[..n] {
            let offset = buffer[..n]
                .iter()
                .zip(actual.iter())
                .position(|(a, b)| a != b)
                .unwrap();
            return Err(format!(
                "Verification mismatch at byte {}",
                done + offset as u64
            ));
        }
        done += n as u64;
        if done < size {
            progress(done);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn exact_boundary_and_partial_tail() {
        for size in [1, 4, 5, 8, 9] {
            let source = b"123456789extra";
            let mut out = Vec::new();
            let mut events = Vec::new();
            copy(&source[..], &mut out, size, &mut [0; 4], |n| events.push(n)).unwrap();
            assert_eq!(out, &source[..size as usize]);
            assert!(events.iter().all(|n| *n < size));
            compare(out.as_slice(), &source[..], size, &mut [0; 4], |_| {}).unwrap();
        }
    }

    #[test]
    fn short_image_and_short_target_fail() {
        let src = &b"abc"[..];
        assert!(copy(src, io::sink(), 4, &mut [0; 2], |_| {}).is_err());
        assert!(compare(src, &src[..2], 3, &mut [0; 2], |_| {}).is_err());
        assert!(compare(&src[..2], src, 3, &mut [0; 2], |_| {}).is_err());
    }

    #[test]
    fn reports_first_mismatch_in_tail() {
        let msg = compare(&b"abcdefgh"[..], &b"abcdefxx"[..], 8, &mut [0; 5], |_| {}).unwrap_err();
        assert_eq!(msg, "Verification mismatch at byte 6");
    }

    #[test]
    fn partial_write_failure_does_not_report_completion() {
        let mut target = [0; 5];
        let mut events = Vec::new();
        let result = copy(&b"12345678"[..], &mut target[..], 8, &mut [0; 4], |n| {
            events.push(n)
        });
        assert!(result.is_err());
        assert_eq!(events, vec![4]);
    }

    #[test]
    #[ignore = "manual 256 MiB regular-file benchmark, no device access"]
    fn benchmark_buffers() {
        use std::io::Seek;
        use std::{fs, time::Instant};
        let size = 256 * 1024 * 1024;
        let dir = std::env::temp_dir().join(format!("flashbang-bench-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let open = |name| {
            fs::OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(dir.join(name))
                .unwrap()
        };
        let mut src = open("image");
        let mut dest = open("target");
        let data = vec![0xa7; CHUNK];
        for _ in 0..size / CHUNK {
            src.write_all(&data).unwrap();
        }
        src.sync_all().unwrap();
        for kb in [4096, 1024, 256, 256, 1024, 4096] {
            let mut buf = vec![0; kb * 1024];
            src.rewind().unwrap();
            dest.rewind().unwrap();
            let start = Instant::now();
            copy(&src, &dest, size as u64, &mut buf, |_| {}).unwrap();
            dest.sync_all().unwrap();
            let write = start.elapsed();
            src.rewind().unwrap();
            dest.rewind().unwrap();
            buf.resize(2 * kb * 1024, 0);
            let start = Instant::now();
            compare(&src, &dest, size as u64, &mut buf, |_| {}).unwrap();
            println!(
                "{kb} KiB chunks: copy+sync {write:?}, warm compare {:?}",
                start.elapsed()
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
