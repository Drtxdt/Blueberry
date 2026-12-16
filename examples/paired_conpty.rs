//! Byte-preserving 120×30 ConPTY relay for docs/validation/powershell.
//! The fixture supplies an isolated environment. Send raw terminal input on
//! stdin and close it to end the fixture without submitting an exit command.

use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    env,
    io::{self, Read, Write},
    path::Path,
    thread,
};

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let program = args.next().context("expected a fixture program")?;
    let mut session = blueberry::pty::spawn(
        Path::new(&program),
        &args.collect::<Vec<_>>(),
        &env::current_dir()?,
        &BTreeMap::new(),
        30,
        120,
    )?;
    let output = thread::spawn(move || -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        let mut bytes = [0; 16384];
        loop {
            let n = session.reader.read(&mut bytes)?;
            if n == 0 {
                return Ok(());
            }
            stdout.write_all(&bytes[..n])?;
            stdout.flush()?;
        }
    });
    // Always tear down the controlled child, including after a pipe error.
    let input = io::copy(&mut io::stdin().lock(), &mut session.writer);
    drop(session.writer);
    let _ = session.child.kill();
    let _ = session.child.wait();
    drop(session.master);
    let result = output
        .join()
        .map_err(|_| anyhow::anyhow!("reader exited"))?;
    input?;
    if let Err(error) = result
        && error.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(error.into());
    }
    Ok(())
}
