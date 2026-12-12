//! Per-instance credentials, distinct from Microsoft and offline profiles.
use crate::{account::AccountManager, error::AppResult, http, instance, util};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, IsTerminal, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

const ELY: &str = "https://account.ely.by/api/authlib-injector";
const JAR: &str = "authlib-injector-1.2.8.jar";
const URL: &str = "https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar";
pub const SHA256: &str = "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10";

pub struct Profile {
    pub name: String,
    pub uuid: String,
    pub access: String,
    pub client: String,
}

fn safe_json(response: ureq::Response) -> AppResult<Value> {
    let mut buf = Vec::new();
    response
        .into_reader()
        .take(1_048_577)
        .read_to_end(&mut buf)
        .map_err(|_| "[external] Response interrupted")?;
    if buf.len() > 1_048_576 {
        return Err("[external] Response too large".into());
    }
    serde_json::from_slice(&buf).map_err(|_| "[external] Invalid JSON reply".into())
}

struct Provider {
    root: String,
}
impl Provider {
    fn new(input: &str) -> AppResult<Self> {
        let raw = match input.trim() {
            "ely.by" | "https://ely.by" | "https://ely.by/" => ELY,
            other => other,
        };
        let url = Url::parse(raw).map_err(|_| "Use an HTTPS API root or ely.by")?;
        // A test socket must be explicitly enabled for the exact loopback port.
        let fixture = url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port().is_some()
            && std::env::var("HOT_RS_FIXTURE_ORIGIN")
                .is_ok_and(|s| s == url.origin().ascii_serialization());
        if !fixture && url.scheme() != "https"
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || raw.chars().any(char::is_control)
            || raw.contains('\\')
            || raw.len() > 1024
        {
            return Err("Expected an HTTPS API root without credentials, query or fragment".into());
        }
        Ok(Self {
            root: url.as_str().trim_end_matches('/').to_owned(),
        })
    }

    fn discover(raw: &str) -> AppResult<(Self, Value)> {
        let mut service = Self::new(raw)?;
        for _ in 0..4 {
            let response = http::auth_agent(&service.root)
                .get(&service.root)
                .timeout(Duration::from_secs(15))
                .set("Accept", "application/json")
                .call()
                .map_err(|_| "[external:discovery] Check the API address and network.")?;
            if let Some(location) = response.header("X-Authlib-Injector-API-Location") {
                let current = Url::parse(&format!("{}/", service.root))?;
                let next = current
                    .join(location)
                    .map_err(|_| "Invalid provider location")?;
                if current.origin() != next.origin() {
                    return Err(
                        "Discovery changed origin. Enter the trusted API root explicitly.".into(),
                    );
                }
                let new = Self::new(next.as_str())?;
                if new.root != service.root {
                    service = new;
                    continue;
                }
            }
            if response.status() != 200 {
                return Err("[external:discovery] Redirect refused".into());
            }
            let data = safe_json(response)?;
            if !data["skinDomains"].is_array() || data.to_string().len() > 16384 {
                return Err("[external:discovery] Invalid authlib-injector metadata".into());
            }
            return Ok((service, data));
        }
        Err("Too many API location changes".into())
    }

    fn endpoint(&self, action: &str) -> String {
        if self.root == ELY {
            format!("https://authserver.ely.by/auth/{action}")
        } else {
            format!("{}/authserver/{action}", self.root)
        }
    }
    fn payload(&self, action: &str, body: &Value) -> Value {
        if self.root != ELY {
            return body.clone();
        }
        match action {
            "validate" | "invalidate" => json!({"accessToken":body["accessToken"]}),
            "authenticate" => {
                json!({"username":body["username"],"password":body["password"],"clientToken":body["clientToken"],"requestUser":false})
            }
            _ => {
                json!({"accessToken":body["accessToken"],"clientToken":body["clientToken"],"requestUser":false})
            }
        }
    }
    fn post(&self, action: &str, body: &Value) -> AppResult<(u16, Value)> {
        let url = self.endpoint(action);
        let response = http::auth_agent(&url)
            .post(&url)
            .timeout(Duration::from_secs(20))
            .set("Accept", "application/json")
            .send_json(self.payload(action, body));
        match response {
            Ok(reply) if matches!(reply.status(),200|204)&&matches!(action,"validate"|"invalidate")=>{
                let status=reply.status();
                let mut probe=[0;1];
                if status==200&&reply.into_reader().read(&mut probe).ok()!=Some(0){return Err("[external] Unexpected token validation body".into())}
                Ok((status,Value::Null))
            }
            Ok(reply) if reply.status()==200=>Ok((200,safe_json(reply)?)),
            Err(ureq::Error::Status(code,_)) if action=="validate"&&(matches!(code,401|403)||self.root==ELY&&code==400)=>Ok((code,Value::Null)),
            Err(ureq::Error::Status(code,_))=>Err(format!("[external:{action}] HTTP {code}. Check provider credentials, 2FA or service limits.").into()),
            _=>Err(format!("[external:{action}] Transport failure or redirect rejected").into())
        }
    }
    fn authenticate(
        &self,
        username: &str,
        secret: &str,
        choose: impl FnOnce(&[Value]) -> AppResult<usize>,
    ) -> AppResult<Profile> {
        let mut random = [0u8; 16];
        getrandom::getrandom(&mut random).map_err(|_| "No secure random source")?;
        let client = hex::encode(random);
        let (_,data)=self.post("authenticate",&json!({"agent":{"name":"Minecraft","version":1},"username":username,"password":secret,"clientToken":client,"requestUser":false}))?;
        if data["selectedProfile"].is_object() {
            return profile(&data, &client, None);
        }
        let profiles = data["availableProfiles"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 256)
            .ok_or("[external] No selectable profile")?;
        let index = if profiles.len() == 1 {
            0
        } else {
            choose(profiles)?
        };
        let (uuid, name) = identity(profiles.get(index).ok_or("Invalid profile choice")?)?;
        let access = token(&data, &client)?;
        let (_,selected)=self.post("refresh",&json!({"accessToken":access,"clientToken":client,"selectedProfile":{"id":uuid,"name":name},"requestUser":false}))?;
        profile(&selected, &client, Some(&uuid))
    }
}

fn identity(value: &Value) -> AppResult<(String, String)> {
    let id = value["id"].as_str().unwrap_or_default();
    let name = value["name"].as_str().unwrap_or_default();
    if id.len() != 32
        || !id.bytes().all(|v| v.is_ascii_hexdigit())
        || id.bytes().all(|v| v == b'0')
        || name.is_empty()
        || name.chars().count() > 32
        || name.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\' | '$' | '\u{202e}')
        })
    {
        return Err("[external] Invalid profile returned by provider".into());
    }
    Ok((id.to_ascii_lowercase(), name.to_owned()))
}
fn token<'a>(response: &'a Value, client: &str) -> AppResult<&'a str> {
    if response["clientToken"] != client {
        return Err("[external] Client token mismatch".into());
    }
    response["accessToken"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 32768 && !s.chars().any(char::is_control))
        .ok_or_else(|| "[external] Invalid access token".into())
}
fn profile(response: &Value, client: &str, expected: Option<&str>) -> AppResult<Profile> {
    let (uuid, name) = identity(&response["selectedProfile"])?;
    if expected.is_some_and(|uid| !uid.eq_ignore_ascii_case(&uuid)) {
        return Err(
            "[external] The provider returned a different identity. Rebind explicitly.".into(),
        );
    }
    Ok(Profile {
        uuid,
        name,
        client: client.into(),
        access: token(response, client)?.into(),
    })
}
pub fn prompt(label: &str) -> AppResult<String> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("An interactive terminal is required".into());
    }
    let input = crate::auth::read_entry(label, false)?;
    if input.trim().is_empty() {
        return Err("Cancelled".into());
    }
    Ok(input.trim().into())
}
pub fn login(dir: &Path, id: &str, raw: Option<&str>) -> AppResult<String> {
    util::validate_component(id)?;
    let root = dir.canonicalize()?;
    let desc = root.join("versions").join(id).join(format!("{id}.json"));
    instance::check_no_redirects(&root, &desc)?;
    if !desc.is_file() {
        return Err("Select an installed instance using -v first.".into());
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("External sign-in requires an interactive terminal. Never put credentials in arguments.".into());
    }
    let mut accounts = AccountManager::new(dir)?;
    let input = match raw {
        Some(s) => s.to_owned(),
        None => prompt("Yggdrasil API (https://… or ely.by) · 服务地址: ")?,
    };
    let (provider, _) = Provider::discover(&input)?;
    if accounts
        .accounts()
        .get(format!("ygg:{id}"))
        .is_some_and(|v| v["provider"] != provider.root)
    {
        return Err("Unbind the previous provider first".into());
    }
    println!("\n  External account · 外置登录\n  {id} → {}\n  Only use this provider's credentials. NEVER enter a Microsoft password.\n  仅输入该服务专用的凭据，切勿输入微软密码。",provider.root);
    if provider.root == ELY {
        println!("  Ely.by: https://authserver.ely.by · 2FA: password:code")
    }
    if prompt("Trust and bind this instance? / 信任并绑定？ [y/N] ")? != "y" {
        return Err("Cancelled".into());
    }
    let username = prompt("Provider username / 外置账号: ")?;
    let input = crate::auth::read_entry(
        "Provider password / 外置密码 (hidden · Esc cancels): ",
        true,
    );
    let secret = Zeroizing::new(input?);
    if secret.is_empty() {
        return Err("Cancelled".into());
    }
    let p = provider.authenticate(&username, &secret, |profiles| {
        for (i, p) in profiles.iter().enumerate() {
            println!("  {}  {}", i + 1, identity(p)?.1)
        }
        prompt("Profile number / 角色编号: ")?
            .parse::<usize>()
            .ok()
            .and_then(|v| v.checked_sub(1))
            .ok_or_else(|| "Invalid selection".into())
    })?;
    drop(secret);
    accounts.set_external(id, &provider.root, &p)?;
    Ok(format!(
        "Bound / 已绑定: {id} → {} ({})",
        p.name, provider.root
    ))
}

fn saved<'a>(row: &'a Value, key: &str) -> AppResult<&'a str> {
    row[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "[external] Incomplete binding. Sign in again.".into())
}
pub fn ensure_session(accounts: &mut AccountManager, row: &mut Value) -> AppResult<String> {
    let provider = Provider::new(saved(row, "provider")?)?;
    let access = saved(row, "access_token")?;
    let client = saved(row, "client_token")?;
    let body = json!({"accessToken":access,"clientToken":client});
    if matches!(provider.post("validate", &body)?.0, 200 | 204) {
        return Ok(access.to_owned());
    }
    let (_, response) = provider.post("refresh", &body)?;
    let p = profile(&response, client, Some(saved(row, "uuid")?))?;
    accounts.set_external(saved(row, "instance")?, &provider.root, &p)?;
    row["username"] = p.name.into();
    row["access_token"] = p.access.clone().into();
    Ok(p.access)
}
pub fn logout(dir: &Path, id: &str, revoke: bool) -> AppResult<String> {
    let mut accounts = AccountManager::new(dir)?;
    if revoke {
        if accounts.accounts().get(format!("ygg:{id}")).is_none() {
            return Err("No external account bound to this instance".into());
        }
        let row = accounts
            .for_instance(id, false)?
            .ok_or("No external binding")?;
        let provider = Provider::new(saved(&row, "provider")?)?;
        provider.post("invalidate",&json!({"accessToken":saved(&row,"access_token")?,"clientToken":saved(&row,"client_token")?}))?;
    }
    accounts.unbind(id)?;
    Ok(format!("Unbound / 已解绑: {id}"))
}

pub fn injector(dir: &Path, dry_run: bool) -> AppResult<PathBuf> {
    let root = dir.canonicalize()?;
    let path = root.join(".hot-rs").join(JAR);
    instance::check_no_redirects(&root, &path)?;
    if path.to_string_lossy().contains('=') {
        return Err("The injector path cannot contain '='".into());
    }
    if dry_run {
        return Ok(path);
    }
    let present = path.exists();
    let source = if present {
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err("[injector] Not a regular file".into());
        }
        Box::new(fs::File::open(&path)?) as Box<dyn Read>
    } else {
        let r = http::auth_agent(URL)
            .get(URL)
            .timeout(Duration::from_secs(60))
            .call()
            .map_err(|_| {
                "[injector] Could not obtain build 56. Install the pinned JAR manually."
            })?;
        if r.status() != 200 {
            return Err("[injector] Redirect refused; manual verification required".into());
        }
        r.into_reader()
    };
    let mut bytes = Vec::new();
    source.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if hex::encode(Sha256::digest(&bytes)) != SHA256 {
        return Err("[injector] SHA-256 mismatch; launch blocked. Remove the untrusted file and run install-injector.".into());
    }
    if !present {
        util::atomic_write(&path, &bytes)?
    }
    Ok(path)
}
pub fn agent_arg(dir: &Path, id: &str, row: &Value, dry_run: bool) -> AppResult<String> {
    if saved(row, "instance")? != id {
        return Err("The external identity belongs to another instance".into());
    }
    let provider = Provider::new(saved(row, "provider")?)?;
    Ok(format!(
        "-javaagent:{}={}",
        injector(dir, dry_run)?.display(),
        provider.root
    ))
}
pub fn prefetched(row: &Value) -> AppResult<String> {
    let root = saved(row, "provider")?;
    let (provider, data) = Provider::discover(root)?;
    if root != provider.root {
        return Err("Provider location changed. Unbind and sign in again.".into());
    }
    Ok(format!(
        "-Dauthlibinjector.yggdrasil.prefetched={}",
        STANDARD.encode(serde_json::to_vec(&data)?)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ely_fields_are_not_interchangeable_with_generic_yggdrasil() {
        let p = Provider::new("ely.by").unwrap();
        let body = json!({"password":"dummy:123456","accessToken":"dummy-access","clientToken":"dummy-client","selectedProfile":{"id":"abc"},"agent":{}});
        assert_eq!(
            p.payload("validate", &body),
            json!({"accessToken":"dummy-access"})
        );
        assert_eq!(p.payload("invalidate", &body), p.payload("validate", &body));
        assert!(p.payload("refresh", &body)["selectedProfile"].is_null());
        assert_eq!(p.payload("authenticate", &body)["password"], "dummy:123456");
        assert!(p.payload("authenticate", &body)["agent"].is_null());
        assert_eq!(
            Provider::new("https://example.invalid")
                .unwrap()
                .payload("refresh", &body),
            body
        );
    }
    #[test]
    fn providers_and_ely_use_separate_protocol_urls() {
        for raw in [
            "http://example.com",
            "https://user:pass@host",
            "https://host?x",
            "file:///tmp/file",
            "https://host/api#fragment",
        ] {
            assert!(Provider::new(raw).is_err())
        }
        assert_eq!(
            Provider::new("ely.by").unwrap().endpoint("authenticate"),
            "https://authserver.ely.by/auth/authenticate"
        );
        assert_eq!(
            Provider::new("https://example.org/api/")
                .unwrap()
                .endpoint("refresh"),
            "https://example.org/api/authserver/refresh"
        );
    }
    #[test]
    fn pinned_agent_tampering_and_wrong_instance_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = injector(dir.path(), true).unwrap();
        util::atomic_write(&path, b"tampered").unwrap();
        assert!(injector(dir.path(), false).is_err());
        assert!(agent_arg(
            dir.path(),
            "two",
            &json!({"instance":"one","provider":ELY}),
            true
        )
        .is_err());
    }
    #[test]
    fn profile_must_match_client_and_uuid() {
        let response = json!({"clientToken":"a","accessToken":"private","selectedProfile":{"id":"01234567890123456789012345678901","name":"User"}});
        assert!(profile(&response, "a", None).is_ok());
        assert!(profile(&response, "b", None).is_err());
        assert!(profile(&response, "a", Some("other")).is_err());
    }
}
