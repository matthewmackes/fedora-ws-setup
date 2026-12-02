//! `org.mde.MediaCache` on the session bus: a thin skin over [`crate::api::Api`], plus a client for Video, Music and
//! Settings. Method errors reach the caller as D-Bus errors with a plain message; nothing here touches the file system.

use crate::api::Api;
use std::sync::Mutex;
use zbus::blocking::{connection, Connection};

pub const NAME: &str = "org.mde.MediaCache";
pub const PATH: &str = "/org/mde/MediaCache";

struct Iface(Mutex<Api>);

fn fail<E: std::fmt::Display>(e: E) -> zbus::fdo::Error {
    zbus::fdo::Error::Failed(e.to_string())
}

#[zbus::interface(name = "org.mde.MediaCache")]
impl Iface {
    /// `(kind, detail)`: `("local", path)` or `("stream", reason)`. Empty `server_version` = server unreachable.
    fn resolve(&self, server_id: &str, item_id: &str, server_version: &str) -> zbus::fdo::Result<(String, String)> {
        self.0.lock().map_err(fail)?.resolve(server_id, item_id, server_version).map_err(fail)
    }

    /// `(bytes, items, pinned)`.
    fn stats(&self) -> zbus::fdo::Result<(u64, u32, u32)> {
        self.0.lock().map_err(fail)?.stats().map_err(fail)
    }

    fn pin(&self, server_id: &str, item_id: &str, on: bool) -> zbus::fdo::Result<bool> {
        self.0.lock().map_err(fail)?.pin(server_id, item_id, on).map_err(fail)
    }

    fn on_this_box(&self) -> zbus::fdo::Result<Vec<(String, String)>> {
        self.0.lock().map_err(fail)?.on_this_box().map_err(fail)
    }
}

/// Serve `api` on the bus at `address` (the session bus when `None`). The returned connection keeps the service alive.
pub fn serve(api: Api, address: Option<&str>) -> zbus::Result<Connection> {
    let b = match address {
        Some(a) => connection::Builder::address(a)?,
        None => connection::Builder::session()?,
    };
    b.name(NAME)?.serve_at(PATH, Iface(Mutex::new(api)))?.build()
}

/// What a client sees.
pub struct Client {
    proxy: zbus::blocking::Proxy<'static>,
}

impl Client {
    pub fn connect(address: Option<&str>) -> zbus::Result<Client> {
        let conn = match address {
            Some(a) => connection::Builder::address(a)?.build()?,
            None => Connection::session()?,
        };
        Ok(Client { proxy: zbus::blocking::Proxy::new_owned(conn, NAME, PATH, NAME)? })
    }

    pub fn resolve(&self, server_id: &str, item_id: &str, server_version: &str) -> zbus::Result<(String, String)> {
        self.proxy.call("Resolve", &(server_id, item_id, server_version))
    }

    pub fn stats(&self) -> zbus::Result<(u64, u32, u32)> {
        self.proxy.call("Stats", &())
    }

    pub fn pin(&self, server_id: &str, item_id: &str, on: bool) -> zbus::Result<bool> {
        self.proxy.call("Pin", &(server_id, item_id, on))
    }

    pub fn on_this_box(&self) -> zbus::Result<Vec<(String, String)>> {
        self.proxy.call("OnThisBox", &())
    }
}
