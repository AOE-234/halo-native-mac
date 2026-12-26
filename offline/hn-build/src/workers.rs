//! Converts many shaders at once, each in a worker process. airconv ends its process on things it does not support, and
//! that has to count as one named failure, not end the run. So does a shader that takes longer than the limit; real ones
//! take well under a second. A worker is this program again with the argument `worker`; it answers one job at a time.
use crate::airconv;
use hn_shaders::{
    Res,
    bytes::{Reader, Writer},
    package::{Function, read_function, write_function},
    state::Variant,
};
use std::{
    io::{Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, channel},
    },
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(20);

pub struct Job {
    pub name: String,
    /// The Direct3D shader.
    pub code: Arc<Vec<u8>>,
    pub variant: Variant,
}

/// Length, then the bytes. `None` at the end of the stream.
fn receive(from: &mut impl Read) -> Option<Vec<u8>> {
    let mut size = [0; 4];
    from.read_exact(&mut size).ok()?;
    let mut all = vec![0; u32::from_le_bytes(size) as usize];
    from.read_exact(&mut all).ok()?;
    Some(all)
}

fn send(to: &mut impl Write, message: &[u8]) -> std::io::Result<()> {
    let mut w = Writer::default();
    w.bytes(message);
    to.write_all(&w.0)?;
    to.flush()
}

fn answer(message: &[u8]) -> Res<Function> {
    let mut r = Reader::new(message);
    let name = r.text()?;
    let code = r.bytes()?;
    let variant = Variant::read(&mut r)?;
    r.end()?;
    airconv::convert(&name, code, &variant)
}

/// The worker's side.
pub fn serve() {
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    while let Some(message) = receive(&mut input) {
        let mut w = Writer::default();
        match answer(&message) {
            Ok(f) => {
                w.flag(true);
                write_function(&mut w, &f);
            }
            Err(e) => {
                w.flag(false);
                w.text(&e);
            }
        }
        if send(&mut output, &w.0).is_err() {
            return; // nobody listens any more
        }
    }
}

struct Worker {
    child: Child,
    /// Closed to say that there is no more work.
    input: Option<ChildStdin>,
    answers: Receiver<Vec<u8>>,
}

impl Drop for Worker {
    /// Never leaves a process behind, whichever way the thread ends.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start() -> Res<Self> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(me)
            .arg("worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("a worker does not start: {e}"))?;
        let (Some(input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("a worker without pipes".into());
        };
        let (sender, answers) = channel();
        std::thread::spawn(move || {
            while let Some(m) = receive(&mut output) {
                if sender.send(m).is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            child,
            input: Some(input),
            answers,
        })
    }

    /// `Err(None)`: the worker is gone.
    fn ask(&mut self, job: &Job) -> Result<Function, Option<String>> {
        let mut w = Writer::default();
        w.text(&job.name);
        w.bytes(&job.code);
        job.variant.write(&mut w);
        send(self.input.as_mut().ok_or(None)?, &w.0).map_err(|_| None)?;
        let answer = self.answers.recv_timeout(LIMIT).map_err(|_| None)?;
        let mut r = Reader::new(&answer);
        let read = r.flag().and_then(|good| {
            if good {
                read_function(&mut r)
            } else {
                Err(r.text()?)
            }
        });
        read.map_err(Some)
    }

    /// Why there was no answer.
    fn end(mut self) -> String {
        // Give a dying process a moment to say how it ended.
        std::thread::sleep(Duration::from_millis(100));
        match self.child.try_wait() {
            Ok(Some(status)) => format!("ended the converter: {status}"),
            _ => format!("not finished after {LIMIT:?}"),
        }
    }

    /// All work is done: the process ends by itself, and in order.
    fn finish(mut self) -> Res<()> {
        drop(self.input.take());
        let status = self.child.wait().map_err(|e| e.to_string())?;
        if status.success() {
            return Ok(());
        }
        Err(format!("a worker had no more work and ended with {status}"))
    }
}

/// Converts all of them. `take` gets each finished one, from several threads. Returns the failures, by name.
pub fn convert_all(jobs: &[Job], take: &(dyn Fn(Function) -> Res<()> + Sync)) -> Res<Vec<String>> {
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(vec![]);
    let threads = std::thread::available_parallelism()
        .map_or(6, |n| n.get())
        .clamp(2, 12);
    std::thread::scope(|s| {
        let work = || -> Res<()> {
            let mut worker = Worker::start()?;
            while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                let made = match worker.ask(job) {
                    Ok(f) => Ok(f),
                    Err(Some(why)) => Err(why),
                    Err(None) => {
                        let why = worker.end();
                        worker = Worker::start().map_err(|e| {
                            // Without a converter every other job would fail too: the other threads stop as well.
                            next.store(jobs.len(), Ordering::Relaxed);
                            format!("{}: {why}; then {e}", job.name)
                        })?;
                        Err(why)
                    }
                };
                if let Err(e) = made.and_then(take) {
                    failed
                        .lock()
                        .map_err(|_| "a thread stopped")?
                        .push(format!("{}: {e}", job.name));
                }
            }
            worker.finish()
        };
        let all: Vec<_> = (0..threads.min(jobs.len().max(1)))
            .map(|_| s.spawn(work))
            .collect();
        all.into_iter()
            .try_for_each(|t| t.join().map_err(|_| "a thread stopped".to_string())?)
    })?;
    let mut failed = failed.into_inner().map_err(|_| "a thread stopped")?;
    failed.sort();
    Ok(failed)
}
