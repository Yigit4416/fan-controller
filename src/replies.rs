//! Bound waits on WMI. A timed-out process cannot supply a late reply to a later request.
use std::{
    io::{BufRead, BufReader},
    process::{Child, ChildStdout},
    sync::mpsc,
    thread,
    time::Duration,
};
pub struct Replies(mpsc::Receiver<String>, Duration);
impl Replies {
    pub fn new(out: ChildStdout) -> Self {
        let (tx, rx) = mpsc::sync_channel(4);
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self(rx, Duration::from_secs(8))
    }
    pub fn next(&mut self, child: &mut Child) -> Result<String, String> {
        let result = self.0.recv_timeout(self.1).map_err(|e| {
            let _ = child.kill();
            format!("PowerShell response failed: {e}")
        });
        self.1 = Duration::from_secs(3);
        result
    }
}
