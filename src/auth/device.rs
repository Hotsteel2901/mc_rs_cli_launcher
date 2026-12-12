//! RFC 8628: interval is a minimum, not a periodic timer.
use super::*;

fn trusted(value: &str) -> bool {
    matches!(
        value.trim_end_matches('/'),
        "https://www.microsoft.com/link"
            | "https://microsoft.com/link"
            | "https://microsoft.com/devicelogin"
            | "https://www.microsoft.com/devicelogin"
            | "https://login.microsoftonline.com/common/oauth2/deviceauth"
    )
}
pub(super) trait Ui {
    fn display(&mut self, uri: &str, user_code: &str, lifetime: u64) -> AppResult<()>;
    fn elapsed(&self) -> Duration;
    fn wait(&mut self, d: Duration) -> AppResult<()>;
}
struct Terminal(Instant, Option<Raw>);
impl Ui for Terminal {
    fn display(&mut self, uri: &str, code: &str, lifetime: u64) -> AppResult<()> {
        println!("\n  Microsoft · Device sign-in\n  1. Open {uri}\n  2. Enter {code} · valid for {lifetime}s\n  Do not share this code. Waiting for approval · Esc / Ctrl+C cancels.");
        io::stdout().flush()?;
        self.1 = Some(Raw::enter()?);
        Ok(())
    }

    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn wait(&mut self, time: Duration) -> AppResult<()> {
        let start = Instant::now();
        while start.elapsed() < time {
            if event::poll(time.saturating_sub(start.elapsed()))?
                && matches!(event::read()?,Event::Key(k) if k.kind!=KeyEventKind::Release && cancel(k))
            {
                return Err("[poll] Cancelled".into());
            }
        }
        Ok(())
    }
}

fn poll(
    ui: &mut impl Ui,
    expires: u64,
    interval: u64,
    mut request: impl FnMut(Duration) -> AppResult<Reply>,
) -> AppResult<Value> {
    let lifetime = Duration::from_secs(expires);
    let mut pause = interval.max(1);
    let mut transport_failures = 0;
    while ui.elapsed() < lifetime {
        ui.wait(Duration::from_secs(pause).min(lifetime.saturating_sub(ui.elapsed())))?;
        let left = lifetime.saturating_sub(ui.elapsed());
        if left.is_zero() {
            break;
        }
        let reply = match request(left.min(Duration::from_secs(15))) {
            Ok(reply) => reply,
            Err(error) => {
                transport_failures += 1;
                if transport_failures >= 4 {
                    return Err(error);
                }
                pause = pause.saturating_mul(2);
                continue;
            }
        };
        if ui.elapsed() >= lifetime {
            break;
        }
        transport_failures = 0;
        match reply.value["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => pause = pause.saturating_add(5),
            _ if matches!(reply.status, 429 | 503) => pause = pause.saturating_add(5),
            _ => return reply.checked("poll"),
        }
        pause = pause.max(reply.after);
    }
    Err("[poll] Device code expired. Restart login.".into())
}

pub(super) fn authorize(service: &Service, client: &str) -> AppResult<Value> {
    authorize_with(service, client, &mut Terminal(Instant::now(), None))
}

pub(super) fn authorize_with(
    service: &Service,
    client: &str,
    terminal: &mut impl Ui,
) -> AppResult<Value> {
    let reply = service.call(
        "device",
        Body::Form(&[("client_id", client), ("scope", MS_SCOPE)]),
    )?;
    let uri = required(&reply, "verification_uri", "device")?;
    let code = required(&reply, "user_code", "device")?;
    let device = required(&reply, "device_code", "device")?;
    let lifetime = reply["expires_in"]
        .as_u64()
        .filter(|v| *v > 0 && *v <= 3600)
        .ok_or("[device] Invalid lifetime")?;
    if !trusted(uri)
        || code.len() > 32
        || !code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("[device] Unexpected verification information".into());
    }
    terminal.display(uri, code, lifetime)?;
    poll(
        terminal,
        lifetime,
        reply["interval"].as_u64().unwrap_or(5),
        |timeout| {
            service.request(
                "poll",
                Body::Form(&[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("client_id", client),
                    ("device_code", device),
                ]),
                timeout,
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Clock {
        delays: Vec<u64>,
        cancel: bool,
    }
    impl Ui for Clock {
        fn display(&mut self, _: &str, _: &str, _: u64) -> AppResult<()> {
            Ok(())
        }
        fn elapsed(&self) -> Duration {
            Duration::from_secs(self.delays.iter().sum())
        }
        fn wait(&mut self, d: Duration) -> AppResult<()> {
            self.delays.push(d.as_secs());
            if self.cancel {
                Err("Cancelled".into())
            } else {
                Ok(())
            }
        }
    }
    fn reply(error: &str) -> Reply {
        Reply {
            status: if error.is_empty() { 200 } else { 400 },
            value: if error.is_empty() {
                json!({"access_token":"ok"})
            } else {
                json!({"error":error,"error_description":"synthetic-secret"})
            },
            after: 0,
        }
    }
    #[test]
    fn pending_slow_down_timeouts_and_retry_after_are_paced() {
        let mut clock = Clock::default();
        let mut replies = [
            Ok(reply("authorization_pending")),
            Ok(reply("slow_down")),
            Err("timeout".into()),
            Ok(Reply {
                status: 429,
                after: 55,
                value: Value::Null,
            }),
            Ok(reply("")),
        ]
        .into_iter();
        assert_eq!(
            poll(&mut clock, 900, 3, |_| replies.next().unwrap()).unwrap()["access_token"],
            "ok"
        );
        assert_eq!(clock.delays, [3, 3, 8, 16, 55]);
    }
    #[test]
    fn expired_declined_and_cancelled_stop_before_another_poll() {
        for error in [
            "authorization_declined",
            "access_denied",
            "bad_verification_code",
            "expired_token",
        ] {
            let mut clock = Clock::default();
            let failure = poll(&mut clock, 900, 5, |_| Ok(reply(error)))
                .unwrap_err()
                .to_string();
            assert!(!failure.contains("synthetic-secret") && clock.delays == [5]);
        }
        let mut clock = Clock::default();
        assert!(poll(&mut clock, 3, 5, |_| panic!()).is_err());
        clock.cancel = true;
        assert!(poll(&mut clock, 100, 5, |_| panic!()).is_err());
    }
    #[test]
    fn only_trusted_verification_links_are_shown() {
        assert!(trusted("https://www.microsoft.com/link"));
        for bad in [
            "https://microsoft.com.example/link",
            "https://microsoft.com/link?bad",
            "http://microsoft.com/link",
        ] {
            assert!(!trusted(bad))
        }
    }
}
