//! Real loopback HTTP, synthetic credentials. No credential host override
//! exists in the release binary.
use super::*;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
};

fn replay(fail: Option<&'static str>, rotate: bool) -> AppResult<MicrosoftAuth> {
    replay_flow("refresh", fail, rotate)
}

fn replay_flow(
    first: &'static str,
    fail: Option<&'static str>,
    rotate: bool,
) -> AppResult<MicrosoftAuth> {
    const APP: &str = "30000000-0203-4531-9012-300000000012";
    let game = tempfile::tempdir()?;
    std::fs::write(game.path().join(client::FILE), APP)?;
    let app = client::Client::resolve(game.path(), None, None).into_id()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let service = Service {
        local: Some(format!("http://{}", listener.local_addr()?)),
    };
    let thread = thread::spawn(move || {
        let mut sequence = vec![first];
        sequence.extend(["xbox", "xsts", "minecraft", "ownership", "profile"]);

        for stage in sequence {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
            let mut buf = BufReader::new(&conn);
            let mut req = String::new();
            let mut len = 0;
            loop {
                let mut line = String::new();
                if buf.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("Content-Length") {
                        len = value.trim().parse::<usize>().unwrap()
                    }
                }
                req.push_str(&line);
            }
            assert!(req.lines().next().unwrap().contains(&format!(" /{stage} ")));
            let mut payload = vec![0; len];
            buf.read_exact(&mut payload).unwrap();
            let payload = String::from_utf8(payload).unwrap();
            if matches!(stage, "browser" | "refresh") {
                assert!(payload.contains(&format!("client_id={APP}")));
            }
            let mut reply = match stage {
                "browser" => {
                    assert!(
                        payload.contains("grant_type=authorization_code")
                            && payload.contains("code_verifier=synthetic-verifier")
                            && payload.contains("code=test%2Bcode")
                    );
                    assert!(payload.contains("redirect_uri=https%3A%2F%2Flogin.microsoftonline.com%2Fcommon%2Foauth2%2Fnativeclient"));
                    assert!(!payload.contains("client_secret"));
                    json!({"access_token":"access","refresh_token":"rotated"})
                }
                "refresh" => {
                    assert!(
                        payload.contains("grant_type=refresh_token")
                            && payload.contains("refresh_token=old%2Bvalue")
                    );
                    assert!(payload.contains("XboxLive.signin+XboxLive.offline_access"));
                    let mut token = json!({"access_token":"access"});
                    if rotate {
                        token["refresh_token"] = "rotation".into()
                    }
                    token
                }
                "xbox" => {
                    assert!(payload.contains("d=access"));
                    json!({"Token":"user","DisplayClaims":{"xui":[{"uhs":"123"}]}})
                }
                "xsts" => {
                    assert!(payload.contains("rp://api.minecraftservices.com/"));
                    json!({"Token":"jwt","DisplayClaims":{"xui":[{"uhs":"123"}]}})
                }
                "minecraft" => {
                    assert!(payload.contains("XBL3.0 x=123;jwt"));
                    json!({"access_token":"mc","expires_in":86400})
                }
                "ownership" => {
                    assert!(req.contains("Bearer mc"));
                    if fail == Some("unowned") {
                        json!({"items":[{"name":"not_a_license"}]})
                    } else {
                        json!({"items":[{"name":"game_minecraft"}]})
                    }
                }
                _ => {
                    assert!(req.contains("Bearer mc"));
                    json!({"id":"c770684f04bc4c16b2f17b62198ad866","name":"Alex"})
                }
            };
            let status = if fail != Some(stage) && reply["error"] == "authorization_pending" {
                "400 Bad Request"
            } else if fail == Some(stage) {
                reply = json!({"error_description":"private-secret","XErr":2148916233u64});
                "403 Forbidden"
            } else {
                "200 OK"
            };
            let data = reply.to_string();
            write!(conn,"HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
            if fail == Some(stage) || (fail == Some("unowned") && stage == "ownership") {
                break;
            }
        }
    });
    let result = match first {
        "browser" => service
            .exchange(&app, "test+code", "synthetic-verifier", MANUAL_REDIRECT)
            .and_then(|token| service.finish(token, None, &app)),
        _ => service.refresh(&app, "old+value"),
    };
    thread.join().unwrap();
    if let Ok(session) = &result {
        assert_eq!(session.client_id, APP);
    }
    result
}

#[test]
fn client_configuration_rejects_legacy_ids_and_placeholders() {
    for id in [
        "",
        "00000000402b5328",
        "placeholder",
        "00000000-0000-0000-0000-000000000000",
    ] {
        assert!(validate_client(id).is_err())
    }
    assert!(validate_client("0b03fbc0-a72b-417b-8136-c97eb9ded4d1").is_ok());
}
#[test]
fn all_failure_stages_are_redacted_and_fail_closed() {
    for stage in [
        "refresh",
        "xbox",
        "xsts",
        "minecraft",
        "ownership",
        "profile",
        "unowned",
    ] {
        let error = replay(Some(stage), true).err().unwrap().to_string();
        assert!(
            error.contains(if stage == "unowned" {
                "ownership"
            } else {
                stage
            }) && !error.contains("private-secret")
        );
    }
}
#[test]
fn refresh_rotates_only_after_a_complete_validated_chain() {
    for rotate in [false, true] {
        let auth = replay(None, rotate).unwrap();
        assert_eq!(auth.username, "Alex");
        assert_eq!(auth.mc_token, "mc");
        assert_eq!(
            auth.refresh_token,
            if rotate { "rotation" } else { "old+value" }
        );
    }
}
#[test]
fn aad_errors_only_show_actionable_identifiers() {
    let error = Reply {
        status: 400,
        value: json!({"error_codes":[7000218],"error_description":"private-secret"}),
    }
    .checked("browser")
    .unwrap_err()
    .to_string();
    assert!(error.contains("AADSTS7000218") && !error.contains("private-secret"));
}

#[test]
fn browser_pkce_exchange_reaches_same_http_handlers() {
    let result = replay_flow("browser", None, false).unwrap();
    assert_eq!(result.mc_token, "mc");
    assert!(replay_flow("browser", Some("browser"), false).is_err());
}
