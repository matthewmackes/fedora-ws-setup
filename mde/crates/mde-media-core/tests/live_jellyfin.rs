//! Live, READ-ONLY checks against a real Jellyfin server. Skipped unless configured:
//!   NV_LIVE_JELLYFIN=http://host:8096  NV_LIVE_USER=name  NV_LIVE_PASS_FILE=/path/to/file
//! The password is read from a file so it never appears in env, argv or output.
//! Each test signs in, reads, and logs out (revoking its own token).

use mde_media_core::jellyfin::{Client, ClientInfo, Error};

fn config() -> Option<(String, String, String)> {
    let base = std::env::var("NV_LIVE_JELLYFIN").ok()?;
    let user = std::env::var("NV_LIVE_USER").ok()?;
    let pass = std::fs::read_to_string(std::env::var("NV_LIVE_PASS_FILE").ok()?).ok()?;
    Some((base, user, pass.trim_end_matches(['\n', '\r']).to_string()))
}

fn client(base: &str) -> Client {
    Client::new(base, ClientInfo::new("NV-LiveTest", "nv-live-test"))
}

#[test]
fn sign_in_browse_and_logout() {
    let Some((base, user, pass)) = config() else {
        eprintln!("skipped: NV_LIVE_* not set");
        return;
    };
    let mut c = client(&base);
    let auth = c.authenticate_by_name(&user, &pass).expect("sign in");
    assert!(!auth.token.is_empty() && !auth.user_id.is_empty());
    c.validate_session().expect("session valid");

    let views = c.get(&format!("/Users/{}/Views", c.user_id())).expect("views");
    let names: Vec<&str> = views["Items"].as_array().unwrap().iter().filter_map(|v| v["Name"].as_str()).collect();
    eprintln!("libraries: {names:?}");

    let movies = c.items("Recursive=true&IncludeItemTypes=Movie&Limit=1").expect("movies");
    let total = c
        .get(&format!("/Users/{}/Items?Recursive=true&IncludeItemTypes=Movie&Limit=1", c.user_id()))
        .unwrap()["TotalRecordCount"]
        .as_u64()
        .unwrap_or(0);
    eprintln!("movies: total={total} first={:?}", movies.first().and_then(|m| m["Name"].as_str()));

    c.logout().expect("logout");
    assert!(!c.is_signed_in());
}

#[test]
fn wrong_password_is_typed_unauthorized() {
    let Some((base, user, _)) = config() else {
        eprintln!("skipped: NV_LIVE_* not set");
        return;
    };
    let mut c = client(&base);
    let err = c.authenticate_by_name(&user, "definitely-not-the-password-xyz").unwrap_err();
    assert!(matches!(err.downcast_ref::<Error>(), Some(Error::Unauthorized)), "{err:#}");
    assert!(format!("{err:#}").contains("http status: 401"));
}

#[test]
fn revoked_token_is_rejected_afterwards() {
    let Some((base, user, pass)) = config() else {
        eprintln!("skipped: NV_LIVE_* not set");
        return;
    };
    let mut c = client(&base);
    let auth = c.authenticate_by_name(&user, &pass).unwrap();
    let stale = client(&base).with_session(&auth.token, &auth.user_id);
    c.logout().unwrap();
    let err = stale.validate_session().unwrap_err();
    assert!(matches!(err.downcast_ref::<Error>(), Some(Error::Unauthorized)), "{err:#}");
}
