//! A TCP stream whose reads wait without a socket timeout. Windows leaves a connection in an
//! indeterminate state once a blocking receive times out (`SO_RCVTIMEO`), so a thread reads the
//! socket without one and the reads here wait on what it forwards.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// The reads forwarded at most, so a peer sending faster than it is read still waits on TCP.
const AHEAD: usize = 8;

#[derive(Debug)]
pub(crate) struct Pumped {
    stream: TcpStream,
    /// What each read of the socket got. In a `Mutex` only to make the stream `Sync`, as
    /// tungstenite's handshake errors need.
    reads: Mutex<Receiver<io::Result<Vec<u8>>>>,
    /// What the last forwarded read holds that wasn't read yet.
    pending: Vec<u8>,
    wait: Duration,
}

impl Pumped {
    /// Starts reading `stream`; a read that finds nothing within `wait` fails with `WouldBlock`.
    pub(crate) fn new(stream: TcpStream, wait: Duration) -> io::Result<Self> {
        // The head was read with a timeout, which the clone would share.
        stream.set_read_timeout(None)?;
        let mut reading = stream.try_clone()?;
        let (sender, reads) = mpsc::sync_channel(AHEAD);
        thread::spawn(move || {
            let mut chunk = vec![0; 16 * 1024];
            loop {
                let read = reading.read(&mut chunk).map(|read| chunk[..read].to_vec());
                let more = read.as_ref().is_ok_and(|bytes| !bytes.is_empty());
                // Once the `Pumped` is dropped this fails, and its shutdown ends the reads.
                _ = sender.send(read);
                if !more {
                    return;
                }
            }
        });
        Ok(Self {
            stream,
            reads: Mutex::new(reads),
            pending: Vec::new(),
            wait,
        })
    }

    /// Like `TcpStream::set_read_timeout`, without its hazard.
    pub(crate) fn set_wait(&mut self, wait: Duration) {
        self.wait = wait;
    }
}

impl Read for Pumped {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pending.is_empty() {
            let reads = self.reads.get_mut().unwrap_or_else(PoisonError::into_inner);
            self.pending = match reads.recv_timeout(self.wait) {
                Ok(read) => read?,
                Err(RecvTimeoutError::Timeout) => return Err(ErrorKind::WouldBlock.into()),
                Err(RecvTimeoutError::Disconnected) => return Ok(0),
            };
        }
        let read = buf.len().min(self.pending.len());
        buf[..read].copy_from_slice(&self.pending[..read]);
        self.pending.drain(..read);
        Ok(read)
    }
}

impl Write for Pumped {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.write(buf)
    }

    /// A `TcpStream` keeps nothing to flush.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Pumped {
    /// Ends the reading thread, which would otherwise wait on the socket for good.
    fn drop(&mut self) {
        _ = self.stream.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, ErrorKind, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::{Duration, Instant};

    use tungstenite::protocol::Role;
    use tungstenite::{Message, WebSocket};

    use super::Pumped;

    const WAIT: Duration = Duration::from_millis(5);

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (client, listener.accept().unwrap().0)
    }

    #[test]
    fn a_message_written_across_several_waits_is_read_whole() {
        let (mut client, server) = pair();
        let text = "a message long enough to need many reads";
        let mut framing = WebSocket::from_raw_socket(Cursor::new(Vec::new()), Role::Client, None);
        framing.send(Message::text(text)).unwrap();
        let frame = framing.get_ref().get_ref().clone();
        // One byte at a time, slower than the reader's wait.
        let writer = thread::spawn(move || {
            for byte in frame {
                thread::sleep(4 * WAIT);
                client.write_all(&[byte]).unwrap();
            }
            client
        });
        let mut socket =
            WebSocket::from_raw_socket(Pumped::new(server, WAIT).unwrap(), Role::Server, None);
        let mut idle = 0;
        let read = loop {
            match socket.read() {
                Err(tungstenite::Error::Io(e)) => {
                    assert_eq!(e.kind(), ErrorKind::WouldBlock);
                    idle += 1;
                }
                read => break read.unwrap(),
            }
        };
        assert_eq!(read, Message::text(text));
        assert!(idle > 2, "read in {idle} waits");
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_read_takes_what_it_has_room_for_and_keeps_the_rest_past_an_earlier_timeout() {
        let (mut client, server) = pair();
        server.set_read_timeout(Some(WAIT)).unwrap();
        let mut pumped = Pumped::new(server, Duration::from_secs(5)).unwrap();
        thread::sleep(10 * WAIT);
        client.write_all(b"abc").unwrap();
        let mut two = [0; 2];
        assert_eq!(pumped.read(&mut two).unwrap(), 2);
        assert_eq!(&two, b"ab");
        let mut rest = [0; 4];
        assert_eq!(pumped.read(&mut rest).unwrap(), 1);
        assert_eq!(rest[0], b'c');
    }

    #[test]
    fn a_read_ends_with_the_stream_and_a_wait_set_later_applies() {
        let (mut client, server) = pair();
        let mut pumped = Pumped::new(server, Duration::from_secs(5)).unwrap();
        pumped.set_wait(WAIT);
        let mut buf = [0; 4];
        let started = Instant::now();
        let idle = pumped.read(&mut buf).unwrap_err();
        assert_eq!(idle.kind(), ErrorKind::WouldBlock);
        assert!(started.elapsed() < Duration::from_secs(1));
        client.write_all(b"x").unwrap();
        pumped.flush().unwrap();
        drop(client);
        assert_eq!(pumped.read(&mut buf).unwrap(), 1);
        assert_eq!(pumped.read(&mut buf).unwrap(), 0);
        // And so does every read after it.
        assert_eq!(pumped.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn a_failed_read_of_the_socket_is_read_as_its_error() {
        let (client, server) = pair();
        let mut pumped = Pumped::new(server, Duration::from_secs(5)).unwrap();
        // A socket closed with bytes it didn't read is reset.
        pumped.write_all(b"unread").unwrap();
        thread::sleep(10 * WAIT);
        drop(client);
        let error = pumped.read(&mut [0; 4]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ConnectionReset);
    }

    #[test]
    fn writes_reach_the_peer_and_dropping_it_ends_the_connection_promptly() {
        let (mut client, server) = pair();
        let mut pumped = Pumped::new(server, WAIT).unwrap();
        pumped.write_all(b"hi").unwrap();
        drop(pumped);
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let started = Instant::now();
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"hi");
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
