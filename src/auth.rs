//! Microsoft consumer public-client OAuth. Browser PKCE and refresh share
//! the same authority, registration, scopes and downstream checks.
use crate::error::AppResult;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{self, IsTerminal, Read, Write},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
mod browser;
pub mod client;
#[cfg(test)]
mod fixtures;

const AUTHORITY: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
const MS_SCOPE: &str = "XboxLive.signin XboxLive.offline_access";
pub const MS_REDIRECT: &str = "http://localhost";
const MANUAL_REDIRECT: &str = "https://login.microsoftonline.com/common/oauth2/nativeclient";
pub fn validate_client(id: &str) -> AppResult<&str> {
    let id = id.trim();
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
        || id.bytes().all(|c| matches!(c, b'-' | b'0'))
    {
        return Err("[config] Enter a nonzero Application (client) ID in UUID format, not a secret. See docs/MICROSOFT.md.".into());
    }
    Ok(id)
}
pub fn preflight(dir: &Path, manual: bool) -> Value {
    let client = client::Client::load(dir);
    json!({"mode":"browser","authority":AUTHORITY,"scope":MS_SCOPE,
        "client_id_format_valid":client.valid(),"registration_verified":false,"network":false,
        "client_id_source":client.source.key(),"saved_client":client.saved,
        "redirect_uri":if manual{MANUAL_REDIRECT}else{MS_REDIRECT},"hint":client.hint()})
}
fn random() -> AppResult<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "Secure randomness unavailable")?;
    Ok(bytes)
}
fn form(items: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(items)
        .finish()
}
fn parse_redirect(redirect: &str, expected_state: &str) -> AppResult<String> {
    let mut url =
        url::Url::parse(redirect).map_err(|_| "[browser] Paste the complete callback URL")?;
    let mut codes = Vec::new();
    let mut states = Vec::new();
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "error" => return Err("[browser] Authorization refused".into()),
            "state" => states.push(v.into_owned()),
            "code" => codes.push(v.into_owned()),
            _ => {}
        }
    }
    url.set_query(None);
    if url.as_str() != MANUAL_REDIRECT
        || states != [expected_state]
        || codes.len() != 1
        || codes[0].is_empty()
    {
        return Err("[browser] Unexpected callback, state or code. Start a new login.".into());
    }
    Ok(codes.remove(0))
}

struct Raw;
impl Raw {
    fn enter() -> AppResult<Self> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(Self)
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}
fn cancel(k: event::KeyEvent) -> bool {
    k.code == KeyCode::Esc
        || k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL)
}
/// Raw mode is active before showing the prompt; Escape and Ctrl-C return to
/// the calling TUI rather than killing it. Never echo a credential.
pub(crate) fn read_entry(label: &str, hidden: bool) -> AppResult<String> {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    let _raw = Raw::enter()?;
    print!("{label}");
    io::stdout().flush()?;
    let mut text = zeroize::Zeroizing::new(String::new());
    loop {
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                _ if cancel(k) => {
                    print!("\r\n");
                    io::stdout().flush()?;
                    return Err("[input] Cancelled".into());
                }
                KeyCode::Enter => {
                    print!("\r\n");
                    io::stdout().flush()?;
                    return Ok(std::mem::take(&mut text));
                }
                KeyCode::Backspace => {
                    if let Some((at, g)) = text.grapheme_indices(true).next_back() {
                        if !hidden {
                            print!("{}", "\x08 \x08".repeat(g.width()))
                        }
                        text.truncate(at);
                    }
                }
                KeyCode::Char(c) if !c.is_control() => {
                    text.push(c);
                    if !hidden {
                        print!("{c}")
                    }
                }
                _ => {}
            },
            Event::Paste(s) => {
                let clean: String = s.chars().filter(|c| !c.is_control()).take(16385).collect();
                if !hidden {
                    print!("{clean}")
                }
                text.push_str(&clean);
            }
            _ => {}
        }
        if !hidden {
            io::stdout().flush()?
        }
        if text.len() > 16384 {
            return Err("[input] Input too long".into());
        }
    }
}
fn required<'a>(data: &'a Value, key: &str, stage: &str) -> AppResult<&'a str> {
    data[key]
        .as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| format!("[{stage}] Missing or invalid {key}").into())
}
struct Reply {
    status: u16,
    value: Value,
}
impl Reply {
    fn checked(self, stage: &str) -> AppResult<Value> {
        if self.status == 200 && self.value["error"].is_null() {
            return Ok(self.value);
        }
        let key = self.value["error"].as_str().unwrap_or_default();
        let aad = self.value["error_codes"][0].as_u64();
        let hint = match (key, aad, self.value["XErr"].as_u64()) {
            (_, Some(70000 | 70008), _) => "The grant is no longer valid. Restart sign-in.",
            (_, Some(7000218), _) => {
                "AADSTS7000218: enable public client flows; do not supply a secret."
            }
            (_, Some(700016), _) => {
                "AADSTS700016: confirm your app ID and personal-account audience."
            }
            (_, Some(50011), _) => "AADSTS50011: register the matching desktop redirect URI.",
            ("invalid_scope", _, _) | (_, Some(70011), _) => {
                "invalid_scope: confirm XboxLive.signin and XboxLive.offline_access."
            }
            ("unauthorized_client" | "invalid_client", _, _) => {
                "Check app registration, audience and Allow public client flows."
            }
            ("authorization_declined" | "access_denied", _, _) => "Authorization denied.",
            ("bad_verification_code" | "expired_token" | "code_expired", _, _) => {
                "Expired or invalid authorization code; restart login."
            }
            ("invalid_grant", _, _) => "Grant expired or revoked; sign in again.",
            (_, _, Some(2148916235)) => "Xbox services are unavailable in this account region.",
            (_, _, Some(2148916236 | 2148916237)) => {
                "Xbox requires additional account verification."
            }
            (_, _, Some(2148916233)) => "Xbox profile missing. Complete setup on xbox.com.",
            (_, _, Some(2148916238)) => "Xbox family authorization required.",
            _ if stage == "profile" && self.status == 404 => {
                "Create your Java Edition profile at minecraft.net."
            }
            _ if matches!(stage, "minecraft" | "ownership" | "profile") && self.status == 403 => {
                "Confirm Minecraft API access approval and account eligibility."
            }
            _ => "Request rejected. Check account permissions and service availability.",
        };
        Err(format!("[{stage}] HTTP {}. {hint}", self.status).into())
    }
}
enum Body<'a> {
    Form(&'a [(&'a str, &'a str)]),
    Json(Value),
    Bearer(&'a str),
}
#[derive(Default)]
struct Service {
    // Test overrides cannot be enabled by an environment variable in a shipped build.
    #[cfg(test)]
    local: Option<String>,
}
impl Service {
    fn exchange(
        &self,
        id: &str,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> AppResult<Value> {
        self.call(
            "browser",
            Body::Form(&[
                ("client_id", id),
                ("grant_type", "authorization_code"),
                ("redirect_uri", redirect_uri),
                ("scope", MS_SCOPE),
                ("code", code),
                ("code_verifier", verifier),
            ]),
        )
    }
    fn request(&self, stage: &str, body: Body<'_>, timeout: Duration) -> AppResult<Reply> {
        let endpoint = match stage {
            "browser" | "refresh" => format!("{AUTHORITY}/token"),
            "xbox" => "https://user.auth.xboxlive.com/user/authenticate".into(),
            "xsts" => "https://xsts.auth.xboxlive.com/xsts/authorize".into(),
            "minecraft" => {
                "https://api.minecraftservices.com/authentication/login_with_xbox".into()
            }
            "ownership" => {
                let mut nonce = random()?;
                nonce[6] = (nonce[6] & 0x0f) | 0x40;
                nonce[8] = (nonce[8] & 0x3f) | 0x80;
                format!(
                    "https://api.minecraftservices.com/entitlements/license?requestId={}",
                    crate::util::format_uuid(&hex::encode(&nonce[..16]))
                )
            }
            "profile" => "https://api.minecraftservices.com/minecraft/profile".into(),
            _ => return Err("Unknown login step".into()),
        };
        #[cfg(test)]
        let endpoint = self
            .local
            .as_ref()
            .map(|local| format!("{local}/{stage}"))
            .unwrap_or(endpoint);
        let agent = crate::http::auth_agent(&endpoint);
        let method = if matches!(body, Body::Bearer(_)) {
            "GET"
        } else {
            "POST"
        };
        let request = agent
            .request(method, &endpoint)
            .timeout(timeout)
            .set("Accept", "application/json")
            .set("User-Agent", "Hot-RS-Launcher");
        let res = match body {
            Body::Form(items) => request
                .set("Content-Type", "application/x-www-form-urlencoded")
                .send_bytes(form(items).as_bytes()),
            Body::Json(value) => request.send_json(value),
            Body::Bearer(token) => request
                .set("Authorization", &format!("Bearer {token}"))
                .call(),
        };
        let response = match res {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(_) => {
                return Err(format!(
                    "[{stage}] Transport failure. Check connectivity, proxy and TLS."
                )
                .into())
            }
        };
        let status = response.status();
        let mut buf = Vec::new();
        response
            .into_reader()
            .take(1_048_577)
            .read_to_end(&mut buf)
            .map_err(|_| format!("[{stage}] Interrupted response"))?;
        if buf.len() > 1_048_576 {
            return Err(format!("[{stage}] Oversized reply").into());
        }
        let value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
        if status == 200 && !value.is_object() {
            return Err(format!("[{stage}] Invalid JSON").into());
        }
        Ok(Reply { status, value })
    }
    fn call(&self, stage: &str, body: Body<'_>) -> AppResult<Value> {
        self.request(stage, body, Duration::from_secs(25))?
            .checked(stage)
    }
    fn refresh(&self, client: &str, previous: &str) -> AppResult<MicrosoftAuth> {
        if previous.is_empty() {
            return Err("[refresh] No refresh token; sign in again.".into());
        }
        let token = self.call(
            "refresh",
            Body::Form(&[
                ("grant_type", "refresh_token"),
                ("client_id", client),
                ("refresh_token", previous),
                ("scope", MS_SCOPE),
            ]),
        )?;
        self.finish(token, Some(previous), client)
    }
    fn finish(
        &self,
        token: Value,
        previous: Option<&str>,
        client: &str,
    ) -> AppResult<MicrosoftAuth> {
        let access = required(&token, "access_token", "token")?;
        let refresh = token["refresh_token"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or(previous)
            .ok_or("[token] No refresh token. Verify XboxLive.offline_access.")?;
        let xbl=self.call("xbox",Body::Json(json!({"Properties":{"AuthMethod":"RPS","SiteName":"user.auth.xboxlive.com","RpsTicket":format!("d={access}")},
            "RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT"})))?;
        let user = required(&xbl, "Token", "xbox")?;
        let xsts = self.call(
            "xsts",
            Body::Json(
                json!({"Properties":{"SandboxId":"RETAIL","UserTokens":[user]},
            "RelyingParty":"rp://api.minecraftservices.com/","TokenType":"JWT"}),
            ),
        )?;
        let claims = &xsts["DisplayClaims"]["xui"][0];
        let hash = required(claims, "uhs", "xsts")?;
        if xbl["DisplayClaims"]["xui"][0]["uhs"]
            .as_str()
            .is_some_and(|v| v != hash)
        {
            return Err("[xsts] User hash mismatch".into());
        }
        let jwt = required(&xsts, "Token", "xsts")?;
        let data = self.call(
            "minecraft",
            Body::Json(json!({"identityToken":format!("XBL3.0 x={hash};{jwt}")})),
        )?;
        let mc = required(&data, "access_token", "minecraft")?;
        let seconds = data["expires_in"]
            .as_u64()
            .filter(|v| *v > 0 && *v <= 604800)
            .ok_or("[minecraft] Invalid expiry")?;
        let owned = self.call("ownership", Body::Bearer(mc))?;
        if !owned["items"].as_array().is_some_and(|a| {
            a.iter().any(|v| {
                matches!(
                    v["name"].as_str(),
                    Some("game_minecraft" | "product_minecraft")
                )
            })
        }) {
            return Err("[ownership] No recognized Minecraft Java Edition entitlement. Check your account or subscription.".into());
        }
        let profile = self.call("profile", Body::Bearer(mc))?;
        let uuid = required(&profile, "id", "profile")?;
        let username = required(&profile, "name", "profile")?;
        if uuid.len() != 32
            || !uuid.bytes().all(|b| b.is_ascii_hexdigit())
            || username.len() > 16
            || !username
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("[profile] Invalid Java profile".into());
        }
        Ok(MicrosoftAuth {
            client_id: client.to_string(),
            uuid: uuid.into(),
            username: username.into(),
            mc_token: mc.into(),
            refresh_token: refresh.into(),
            expires_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64()
                + seconds as f64,
        })
    }
}

#[derive(Default)]
pub struct MicrosoftAuth {
    pub client_id: String,
    pub username: String,
    pub uuid: String,
    pub mc_token: String,
    pub refresh_token: String,
    pub expires_at: f64,
}
impl MicrosoftAuth {
    pub fn new() -> Self {
        Self::default()
    }
    fn interactive(dir: &Path) -> AppResult<String> {
        let id = client::Client::load(dir).into_id()?;
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err("[config] Login requires an interactive terminal. Run login --check --json instead.".into());
        }
        Ok(id)
    }
    pub fn login(&mut self, dir: &Path) -> AppResult<()> {
        self.browser_login(dir, false)
    }
    pub fn browser_login(&mut self, dir: &Path, manual: bool) -> AppResult<()> {
        let id = Self::interactive(dir)?;
        let listener = if manual {
            None
        } else {
            Some(browser::Callback::bind()?)
        };
        let uri = match &listener {
            Some(l) => l.uri()?,
            None => MANUAL_REDIRECT.to_owned(),
        };
        let redirect_uri = uri.as_str();
        let state = hex::encode(random()?);
        let verifier = zeroize::Zeroizing::new(URL_SAFE_NO_PAD.encode(random()?));
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let args = form(&[
            ("client_id", &id),
            ("scope", MS_SCOPE),
            ("redirect_uri", redirect_uri),
            ("response_type", "code"),
            ("prompt", "select_account"),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        let url = format!("{AUTHORITY}/authorize?{args}");
        println!("  Open the following link in your browser:\n  {url}");
        let _ = webbrowser::open(&url);
        let code = zeroize::Zeroizing::new(if let Some(listener) = listener {
            println!(
                "  Waiting for browser authorization / 等待浏览器授权 (Esc cancels, 5 min)..."
            );
            listener.wait(&state)?
        } else {
            let redirect = zeroize::Zeroizing::new(read_entry(
                "  Paste the complete redirect URL (hidden, Esc cancels): ",
                true,
            )?);
            parse_redirect(redirect.trim(), &state)?
        });
        let service = Service::default();
        let token = service.exchange(&id, &code, &verifier, redirect_uri)?;
        *self = service.finish(token, None, &id)?;
        Ok(())
    }
    pub fn try_refresh(
        &mut self,
        dir: &Path,
        previous: &str,
        issued_for: Option<&str>,
    ) -> AppResult<()> {
        let id = client::Client::load(dir).refresh_id(issued_for)?;
        *self = Service::default().refresh(&id, previous)?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirect_origin_state_and_code_are_required() {
        assert_eq!(
            parse_redirect(
                &format!("{MANUAL_REDIRECT}?code=hello%2Bworld&state=nonce"),
                "nonce"
            )
            .unwrap(),
            "hello+world"
        );
        for suffix in [
            "?code=x",
            "?code=x&state=wrong",
            "?state=nonce",
            "?code=x&state=nonce&state=nonce",
        ] {
            assert!(parse_redirect(&format!("{MANUAL_REDIRECT}{suffix}"), "nonce").is_err());
        }
        assert!(parse_redirect(
            "https://example.org/oauth20_desktop.srf?code=x&state=nonce",
            "nonce"
        )
        .is_err());
    }
}
