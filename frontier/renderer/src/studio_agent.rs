//! All process startup and pipe I/O stay off the render thread.
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command as Process, Stdio},
};

pub(super) struct Client {
    pub tx: SyncSender<Value>,
    pub rx: Receiver<Value>,
}
impl Client {
    pub fn start() -> Result<Self> {
        let (tx, requests) = mpsc::sync_channel::<Value>(8);
        let (responses, rx) = mpsc::sync_channel(32);
        thread::Builder::new().name("Studio Codex".into()).spawn(move||{
            let run=||->Result<()>{
                let mut child=Process::new("python3").args(["-I","-u","-c",include_str!("../../tools/studio_agent.py")])
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
                let mut input=child.stdin.take().unwrap();
                let output=child.stdout.take().unwrap();
                let reply=responses.clone();
                thread::spawn(move||{
                    let mut lines=BufReader::new(output);
                    let mut line=String::new();
                    loop{
                        line.clear();
                        if !matches!(lines.read_line(&mut line),Ok(1..)) {break;}
                        let Ok(event)=serde_json::from_str(&line) else{break};
                        if reply.send(event).is_err(){return}
                    }
                    let _=reply.send(json!({"type":"offline","text":"Codex disconnected. Retry to start a new session."}));
                });
                for request in requests{
                    if writeln!(input,"{request}").is_err(){break;}
                }
                drop(input);
                let _=child.wait();
                Ok(())
            };
            if let Err(e)=run(){let _=responses.send(json!({"type":"offline","text":e.to_string()}));}
        })?;
        Ok(Self { tx, rx })
    }
}
