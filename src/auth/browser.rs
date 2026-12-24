//! One-shot OAuth listener. Only accept the expected loopback origin and session.
use super::*;
use std::net::{TcpListener, TcpStream};

pub(super) struct Callback(TcpListener);
impl Callback {
    pub fn bind() -> AppResult<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|_| "[browser] Cannot bind localhost. Try login --manual-callback.")?;
        listener.set_nonblocking(true)?;
        Ok(Self(listener))
    }
    pub fn uri(&self) -> AppResult<String> {
        Ok(format!("{MS_REDIRECT}:{}", self.0.local_addr()?.port()))
    }
    pub fn wait(self, state: &str) -> AppResult<String> {
        let uri = self.uri()?;
        let _raw = Raw::enter()?;
        let deadline = Instant::now() + Duration::from_secs(300);
        while Instant::now() < deadline {
            if event::poll(Duration::from_millis(60))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind != KeyEventKind::Release && cancel(k) {
                        return Err("[browser] Cancelled".into());
                    }
                }
            }
            match self.0.accept() {
                Ok((mut conn, _)) => {
                    let result = receive(&mut conn, &uri, state);
                    let (status,msg)=match &result{
                        None=>("400 Bad Request","Invalid request. Return to the launcher."),
                        Some(Err(_))=>("400 Bad Request","Authorization declined. Return to the launcher."),
                        Some(Ok(_))=>("200 OK","Authorization received. Close this tab and check the launcher for your Minecraft account status. / 已收到授权，请返回终端查看账号验证结果。"),
                    };
                    let _=write!(conn,"HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{msg}",msg.len());
                    if let Some(result) = result {
                        return result;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e.into()),
            }
        }
        Err("[browser] Timed out after 5 minutes. Restart login.".into())
    }
}
fn receive(conn: &mut TcpStream, uri: &str, state: &str) -> Option<AppResult<String>> {
    conn.set_nonblocking(false).ok()?;
    conn.set_write_timeout(Some(Duration::from_millis(300)))
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut data = zeroize::Zeroizing::new([0u8; 16384]);
    let mut n = 0;
    loop {
        conn.set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
            .ok()?;
        let size = conn.read(&mut data[n..]).ok()?;
        if size == 0 {
            return None;
        }
        n += size;
        if data[..n].windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
    }
    parse_request(std::str::from_utf8(&data[..n]).ok()?, uri, state)
}
fn parse_request(request: &str, uri: &str, state: &str) -> Option<AppResult<String>> {
    let mut lines = request.lines();
    let query = lines
        .next()?
        .strip_prefix("GET /?")?
        .strip_suffix(" HTTP/1.1")?;
    if query.contains(['#', ' ']) {
        return None;
    }
    let mut hosts = lines.take_while(|l| !l.is_empty()).filter_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim())
    });
    if hosts.next()? != uri.strip_prefix("http://")? || hosts.next().is_some() {
        return None;
    }
    let params = || url::form_urlencoded::parse(query.as_bytes());
    if !params()
        .filter(|(k, _)| k == "state")
        .map(|(_, v)| v)
        .eq([state])
    {
        return None;
    }
    if params().any(|(k, _)| k == "error") {
        return Some(Err("[browser] Authorization refused".into()));
    }
    let mut codes = params().filter(|(k, _)| k == "code");
    let code = codes.next()?.1;
    if codes.next().is_some() || code.is_empty() || code.chars().any(char::is_control) {
        return None;
    }
    Some(Ok(code.into_owned()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_accept_current_browser_session() {
        let uri = "http://localhost:3333";
        let parse = |query: &str| {
            parse_request(
                &format!("GET /?{query} HTTP/1.1\r\nHost: localhost:3333\r\n\r\n"),
                uri,
                "ok",
            )
        };
        for q in [
            "state=bad&error=x",
            "code=x",
            "state=ok&state=ok&code=x",
            "state=ok&code=x&code=y",
            "state=ok&code=",
        ] {
            assert!(parse(q).is_none())
        }
        assert!(parse("state=ok&error=denied").unwrap().is_err());
        assert!(parse_request(
            "GET /?state=ok&code=x HTTP/1.1\r\nHost: localhost:44\r\n\r\n",
            uri,
            "ok"
        )
        .is_none());
        assert_eq!(parse("state=ok&code=x%2By").unwrap().unwrap(), "x+y");
    }
}
