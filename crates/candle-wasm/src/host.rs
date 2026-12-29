//! Opt-in WASI Preview 1 console subset. No file descriptors for files or sockets.
use super::*;
use wasmtime::Caller;
const NS: &str = "wasi_snapshot_preview1";
const OUTPUT_LIMIT: usize = 1024 * 1024;

fn mem(c: &mut Caller<'_, Host>) -> Result<Memory> {
    c.get_export("memory")
        .and_then(|v| v.into_memory())
        .context("WASI requires an exported memory")
}
fn word(c: &mut Caller<'_, Host>, p: i32, v: u32) -> Result<()> {
    mem(c)?.write(c, p as u32 as usize, &v.to_le_bytes())?;
    Ok(())
}
// The only descriptors belong to the captured console of this store.
fn open_console(host: &Host, fd: i32) -> bool {
    (1..=2).contains(&fd) && !host.closed[(fd - 1) as usize]
}

pub(super) fn install(linker: &mut Linker<Host>, clocks: bool) -> Result<()> {
    if clocks {
        let origin = std::time::Instant::now();
        linker.func_wrap(
            NS,
            "clock_time_get",
            move |mut c: Caller<'_, Host>,
                  clock: i32,
                  _precision: i64,
                  result: i32|
                  -> Result<i32> {
                let time = match clock {
                    0 => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?,
                    1 => origin.elapsed(),
                    _ => return Ok(28), // EINVAL
                };
                let bytes = (time.as_nanos() as u64).to_le_bytes();
                mem(&mut c)?.write(&mut c, result as u32 as usize, &bytes)?;
                Ok(0)
            },
        )?;
    }
    linker.func_wrap(NS, "fd_close", |mut c: Caller<'_, Host>, fd: i32| -> i32 {
        if !open_console(c.data(), fd) {
            return 8;
        } // EBADF
        c.data_mut().closed[(fd - 1) as usize] = true;
        0
    })?;
    linker.func_wrap(
        NS,
        "fd_seek",
        |c: Caller<'_, Host>, fd: i32, _pos: i64, _whence: i32, _out: i32| -> i32 {
            if open_console(c.data(), fd) { 70 } else { 8 } // ESPIPE or EBADF
        },
    )?;
    linker.func_wrap(
        NS,
        "fd_write",
        |mut c: Caller<'_, Host>, fd: i32, ptr: i32, n: i32, written: i32| -> Result<i32> {
            if !open_console(c.data(), fd) {
                return Ok(8);
            }
            ensure!((0..=65536).contains(&n), "invalid WASI iovec count");
            let memory = mem(&mut c)?;
            let data = memory.data(&c);
            let mut chunk = Vec::new();
            let size = c.data().stdout.len() + c.data().stderr.len();
            for i in 0..n as usize {
                let at = ptr as u32 as usize + i * 8;
                let v = data.get(at..at + 8).context("invalid WASI iovec")?;
                let p = u32::from_le_bytes(v[..4].try_into()?) as usize;
                let len = u32::from_le_bytes(v[4..].try_into()?) as usize;
                ensure!(
                    len <= OUTPUT_LIMIT - size - chunk.len(),
                    "WASI output limit exceeded"
                );
                chunk.extend_from_slice(
                    data.get(p..)
                        .and_then(|d| d.get(..len))
                        .context("invalid WASI write")?,
                );
            }
            word(&mut c, written, chunk.len() as u32)?;
            if fd == 1 {
                c.data_mut().stdout.extend(chunk)
            } else {
                c.data_mut().stderr.extend(chunk)
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(
        NS,
        "args_sizes_get",
        |mut c: Caller<'_, Host>, a: i32, b: i32| -> Result<i32> {
            let args = c.data().args.clone();
            word(&mut c, a, args.len() as u32)?;
            word(&mut c, b, args.iter().map(|s| s.len() as u32 + 1).sum())?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        NS,
        "args_get",
        |mut c: Caller<'_, Host>, a: i32, b: i32| -> Result<i32> {
            let args = c.data().args.clone();
            let memory = mem(&mut c)?;
            let mut pos = b as u32 as usize;
            for (i, arg) in args.iter().enumerate() {
                memory.write(
                    &mut c,
                    a as u32 as usize + 4 * i,
                    &(pos as u32).to_le_bytes(),
                )?;
                memory.write(&mut c, pos, arg.as_bytes())?;
                pos += arg.len();
                memory.write(&mut c, pos, &[0])?;
                pos += 1;
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(
        NS,
        "environ_sizes_get",
        |mut c: Caller<'_, Host>, a: i32, b: i32| -> Result<i32> {
            word(&mut c, a, 0)?;
            word(&mut c, b, 0)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(NS, "environ_get", |_: i32, _: i32| 0i32)?;
    linker.func_wrap(
        NS,
        "proc_exit",
        |mut c: Caller<'_, Host>, status: i32| -> Result<()> {
            c.data_mut().exit = Some(status);
            bail!("WASI exit")
        },
    )?;
    Ok(())
}
