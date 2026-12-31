//! Whether a mailbox server answers as an LMTP server (spec 042).

use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

/// The whole conversation may take this long.
pub const LIMIT: Duration = Duration::from_secs(10);
/// No answer of a mail server is longer; more is not one.
const LONGEST_LINE: usize = 1024;
const MOST_LINES: usize = 64;

/// What the server said first, and how long the conversation took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub greeting: String,
    pub millis: u64,
}

/// Connects, reads the greeting, says `LHLO` and leaves.
///
/// # Errors
/// The reason in words an operator can act on.
pub async fn probe(host: &str, port: u16, name: &str) -> Result<Answered, String> {
    probe_within(host, port, name, LIMIT).await
}

async fn probe_within(
    host: &str,
    port: u16,
    name: &str,
    limit: Duration,
) -> Result<Answered, String> {
    let started = Instant::now();
    let talk = async {
        let stream = TcpStream::connect((host, port))
            .await
            .map_err(|e| reason(&e))?;
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read);
        let greeting = answer(&mut read, "220").await?;
        let hello = format!("LHLO {name}\r\n");
        write
            .write_all(hello.as_bytes())
            .await
            .map_err(|e| reason(&e))?;
        answer(&mut read, "250").await?;
        // Leaving politely; the answer no longer matters.
        let _ = write.write_all(b"QUIT\r\n").await;
        Ok::<_, String>(greeting)
    };
    let greeting = tokio::time::timeout(limit, talk)
        .await
        .map_err(|_| format!("timed out after {} s", limit.as_secs()))??;
    let millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(Answered { greeting, millis })
}

/// The last line of an answer that starts with `code`.
async fn answer<R>(read: &mut R, code: &str) -> Result<String, String>
where
    R: AsyncBufReadExt + Unpin,
{
    let not_lmtp = || "the server did not answer as an LMTP server".to_string();
    for _ in 0..MOST_LINES {
        let mut line = Vec::new();
        let mut limited = (&mut *read).take(LONGEST_LINE as u64);
        let n = limited
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| reason(&e))?;
        if n == 0 || !line.ends_with(b"\n") {
            return Err(not_lmtp());
        }
        let line = String::from_utf8_lossy(&line).trim_end().to_string();
        let shown: String = line.chars().filter(|c| !c.is_control()).take(200).collect();
        if !line.starts_with(code) {
            let said = if line.len() > 3 && line.as_bytes()[..3].iter().all(u8::is_ascii_digit) {
                format!("the server answered: {shown}")
            } else {
                not_lmtp()
            };
            return Err(said);
        }
        // `250-` continues, `250 ` ends.
        if line.as_bytes().get(3) != Some(&b'-') {
            return Ok(shown);
        }
    }
    Err(not_lmtp())
}

fn reason(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::ConnectionRefused => "connection refused".into(),
        ErrorKind::TimedOut => "timed out".into(),
        ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof => {
            "the server closed the connection".into()
        }
        _ if e.to_string().contains("lookup") || e.to_string().contains("resolve") => {
            "the name does not resolve".into()
        }
        _ => format!("could not connect: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// A server that says `lines` after connecting, then answers anything with `reply`.
    async fn server(greeting: &'static str, reply: &'static str) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.write_all(greeting.as_bytes()).await.unwrap();
            let mut buf = [0u8; 256];
            while let Ok(n) = stream.read(&mut buf).await {
                if n == 0 || stream.write_all(reply.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        port
    }

    #[tokio::test]
    async fn a_mailbox_server_answers() {
        let port = server(
            "220 mail.internal Dovecot ready.\r\n",
            "250-mail.internal\r\n250-8BITMIME\r\n250 PIPELINING\r\n",
        )
        .await;
        let answered = probe("127.0.0.1", port, "iris-1").await.unwrap();
        assert_eq!(answered.greeting, "220 mail.internal Dovecot ready.");
    }

    #[tokio::test]
    async fn a_closed_port_is_named() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let e = probe("127.0.0.1", port, "iris-1").await.unwrap_err();
        assert_eq!(e, "connection refused");
    }

    #[tokio::test]
    async fn a_server_of_another_kind_is_told_apart() {
        let port = server("HTTP/1.1 400 Bad Request\r\n\r\n", "").await;
        let e = probe("127.0.0.1", port, "iris-1").await.unwrap_err();
        assert_eq!(e, "the server did not answer as an LMTP server");
    }

    #[tokio::test]
    async fn a_mail_server_that_refuses_lhlo_is_quoted() {
        let port = server("220 mx.internal ESMTP\r\n", "500 5.5.2 unknown command\r\n").await;
        let e = probe("127.0.0.1", port, "iris-1").await.unwrap_err();
        assert_eq!(e, "the server answered: 500 5.5.2 unknown command");
    }

    #[tokio::test]
    async fn a_greeting_without_end_is_not_read_forever() {
        let port = server(Box::leak("x".repeat(5000).into_boxed_str()), "").await;
        let e = probe("127.0.0.1", port, "iris-1").await.unwrap_err();
        assert_eq!(e, "the server did not answer as an LMTP server");
    }

    #[tokio::test]
    async fn a_silent_server_ends_at_the_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let e = probe_within("127.0.0.1", port, "iris-1", Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(e, "timed out after 1 s");
        drop(listener);
    }
}
