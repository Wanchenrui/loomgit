use crate::{mutates, Service};
use loomgit_protocol::{respond, Error};
use serde_json::Value;
use std::{
    collections::HashMap,
    io,
    sync::{mpsc, Arc, Mutex},
    thread,
};

pub const MAX_FRAME: usize = 1024 * 1024;
pub type SendFrame = Arc<dyn Fn(Value) -> io::Result<()> + Send + Sync>;

pub fn monitor(
    finished: &mpsc::Sender<io::Result<()>>,
    task: impl FnOnce() -> io::Result<()> + Send + 'static,
) {
    let finished = finished.clone();
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
            .unwrap_or_else(|_| Err(io::Error::other("RPC thread stopped")));
        let _ = finished.send(result);
    });
}

fn workers(
    service: &Arc<Service>,
    send: &SendFrame,
    finished: &mpsc::Sender<io::Result<()>>,
    count: usize,
) -> mpsc::SyncSender<Value> {
    let (tx, rx) = mpsc::sync_channel(64);
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..count {
        let (rx, service, send) = (rx.clone(), service.clone(), send.clone());
        monitor(finished, move || loop {
            let frame = rx.lock().unwrap().recv();
            match frame {
                Ok(frame) => {
                    if let Some(reply) = service.dispatch(&frame) {
                        send(reply)?;
                    }
                }
                Err(_) => return Ok(()),
            }
        });
    }
    tx
}

pub struct Router {
    service: Arc<Service>,
    reads: mpsc::SyncSender<Value>,
    writes: HashMap<String, mpsc::SyncSender<Value>>,
    send: SendFrame,
    finished: mpsc::Sender<io::Result<()>>,
}

impl Router {
    pub fn new(send: SendFrame, finished: mpsc::Sender<io::Result<()>>) -> Self {
        let events = send.clone();
        let errors = finished.clone();
        let service = Arc::new(Service::with_notifications(Arc::new(move |event| {
            if let Err(error) = events(event) {
                let _ = errors.send(Err(error));
            }
        })));
        Self {
            reads: workers(&service, &send, &finished, 4),
            service,
            send,
            finished,
            writes: HashMap::new(),
        }
    }

    pub fn frame(&mut self, data: &[u8]) -> io::Result<()> {
        let frame: Value = match serde_json::from_slice(data) {
            Ok(value) => value,
            Err(_) => return (self.send)(Error::new(-32700, "无效 JSON。").response(None)),
        };
        // Prompt replies must remain serviceable even if all normal workers await Git.
        if frame["method"] == "auth.reply" {
            if let Some(reply) = self.service.dispatch(&frame) {
                (self.send)(reply)?;
            }
            return Ok(());
        }
        let queue = if mutates(&frame) {
            self.writes
                .entry(self.service.write_key(&frame))
                .or_insert_with(|| workers(&self.service, &self.send, &self.finished, 1))
        } else {
            &self.reads
        };
        match queue.try_send(frame) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(frame)) => {
                if let Some(reply) = respond(&frame, &|_, _| {
                    Err(Error::new(-32002, "请求队列已满，请重试。"))
                }) {
                    (self.send)(reply)?;
                }
                Ok(())
            }
            Err(mpsc::TrySendError::Disconnected(_)) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "RPC queue closed",
            )),
        }
    }
}

impl Drop for Router {
    fn drop(&mut self) {
        self.service.prompts.close();
    }
}
