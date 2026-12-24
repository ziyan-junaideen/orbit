// SPDX-License-Identifier: MPL-2.0
//! Briefly joins a camera's Wi-Fi network through NetworkManager.
use std::collections::HashMap;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use dbus::Path;
use dbus::arg::{PropMap, RefArg, Variant};
use dbus::blocking::{Connection, stdintf::org_freedesktop_dbus::Properties};
use serde::Serialize;

const SERVICE: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SAVED: &str = "org.freedesktop.NetworkManager.Settings.Connection";

const WIFI_DEVICE: u32 = 2;
const ACTIVATED: u32 = 2;
const DEACTIVATED: u32 = 4;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(10);
const JOIN_TIMEOUT: Duration = Duration::from_secs(30);
const RETURN_TIMEOUT: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(250);

type Settings = HashMap<String, PropMap>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub name: String,
    /// This computer already knows the password.
    pub saved: bool,
    pub joined: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Networks {
    /// The Wi-Fi connection this computer would leave and return to.
    current: Option<String>,
    cameras: Vec<Network>,
}

/// Insta360 cameras name their networks like `ONE X 1A2B3C.OSC`.
fn is_camera(name: &str) -> bool {
    name.ends_with(".OSC")
}

struct Manager {
    connection: Connection,
}

impl Manager {
    fn new() -> Result<Self> {
        let connection = Connection::new_system()?;
        let manager = Self { connection };
        manager
            .get::<String>(ROOT, SERVICE, "Version")
            .context("Orbit needs NetworkManager to switch Wi-Fi networks. Connect to the camera's Wi-Fi yourself and run orbit-clock instead")?;
        Ok(manager)
    }

    fn get<T>(&self, path: &str, interface: &str, property: &str) -> Result<T>
    where
        T: for<'a> dbus::arg::Get<'a> + 'static,
    {
        Ok(self
            .connection
            .with_proxy(SERVICE, path, CALL_TIMEOUT)
            .get(interface, property)?)
    }

    /// Resolves an object property, which is `/` when it is unset.
    fn object(&self, path: &str, interface: &str, property: &str) -> Option<Path<'static>> {
        self.get::<Path>(path, interface, property)
            .ok()
            .filter(|path| &**path != "/")
    }

    fn wifi_devices(&self) -> Result<Vec<Path<'static>>> {
        let devices: Vec<Path> = self.get(ROOT, SERVICE, "Devices")?;
        Ok(devices
            .into_iter()
            .filter(|device| {
                self.get::<u32>(device, DEVICE, "DeviceType").ok() == Some(WIFI_DEVICE)
            })
            .collect())
    }

    /// Names of the networks a device can see, with their access points.
    fn visible(&self, device: &str) -> Vec<(String, Path<'static>)> {
        self.get::<Vec<Path>>(device, WIRELESS, "AccessPoints")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|point| {
                let name = self.get::<Vec<u8>>(&point, ACCESS_POINT, "Ssid").ok()?;
                Some((String::from_utf8(name).ok()?, point))
            })
            .collect()
    }

    fn joined(&self, device: &str) -> Option<String> {
        let point = self.object(device, WIRELESS, "ActiveAccessPoint")?;
        String::from_utf8(self.get(&point, ACCESS_POINT, "Ssid").ok()?).ok()
    }

    /// Finds a saved connection for a visible network.
    fn saved(&self, device: &str, name: &str) -> Option<Path<'static>> {
        self.get::<Vec<Path>>(device, DEVICE, "AvailableConnections")
            .ok()?
            .into_iter()
            .find(|path| {
                self.connection
                    .with_proxy(SERVICE, path, CALL_TIMEOUT)
                    .method_call(SAVED, "GetSettings", ())
                    .is_ok_and(|(settings,): (Settings,)| {
                        settings
                            .get("802-11-wireless")
                            .and_then(|wireless| dbus::arg::prop_cast::<Vec<u8>>(wireless, "ssid"))
                            .is_some_and(|ssid| ssid == name.as_bytes())
                    })
            })
    }

    fn scan(&self, device: &str) {
        let before = self.get::<i64>(device, WIRELESS, "LastScan").ok();
        // NetworkManager refuses scans in quick succession. Recent results
        // are still available then.
        let requested: Result<(), _> = self
            .connection
            .with_proxy(SERVICE, device, CALL_TIMEOUT)
            .method_call(WIRELESS, "RequestScan", (PropMap::new(),));
        if requested.is_err() {
            return;
        }
        let deadline = Instant::now() + SCAN_TIMEOUT;
        while Instant::now() < deadline
            && self.get::<i64>(device, WIRELESS, "LastScan").ok() == before
        {
            sleep(POLL);
        }
    }

    fn activate(&self, saved: &str, device: &str) -> Result<Path<'static>> {
        let (active,) = self
            .connection
            .with_proxy(SERVICE, ROOT, CALL_TIMEOUT)
            .method_call(
                SERVICE,
                "ActivateConnection",
                (Path::from(saved), Path::from(device), Path::from("/")),
            )?;
        Ok(active)
    }

    /// Joins with a password without saving it. NetworkManager also leaves the
    /// network by itself if Orbit exits.
    fn join_once(
        &self,
        name: &str,
        password: &str,
        device: &str,
        point: &str,
    ) -> Result<Path<'static>> {
        let text =
            |value: &str| -> Variant<Box<dyn RefArg>> { Variant(Box::new(value.to_owned())) };
        let settings: Settings = HashMap::from([
            (
                "connection".into(),
                PropMap::from([
                    ("id".into(), text(name)),
                    ("type".into(), text("802-11-wireless")),
                    (
                        "autoconnect".into(),
                        Variant(Box::new(false) as Box<dyn RefArg>),
                    ),
                ]),
            ),
            (
                "802-11-wireless".into(),
                PropMap::from([(
                    "ssid".into(),
                    Variant(Box::new(name.as_bytes().to_vec()) as Box<dyn RefArg>),
                )]),
            ),
            (
                "802-11-wireless-security".into(),
                PropMap::from([
                    ("key-mgmt".into(), text("wpa-psk")),
                    ("psk".into(), text(password)),
                ]),
            ),
        ]);
        let options = PropMap::from([
            ("persist".into(), text("volatile")),
            ("bind-activation".into(), text("dbus-client")),
        ]);
        let (_, active, _): (Path, Path, PropMap) = self
            .connection
            .with_proxy(SERVICE, ROOT, CALL_TIMEOUT)
            .method_call(
                SERVICE,
                "AddAndActivateConnection2",
                (settings, Path::from(device), Path::from(point), options),
            )?;
        Ok(active)
    }

    fn wait_until_active(&self, active: &str, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            // The object disappears once activation has failed.
            match self.get::<u32>(active, ACTIVE, "State") {
                Ok(ACTIVATED) => return Ok(()),
                Ok(DEACTIVATED) | Err(_) => {
                    bail!("the connection was refused. Check the camera's Wi-Fi password")
                }
                Ok(_) => sleep(POLL),
            }
        }
        bail!("the connection timed out")
    }

    /// Whether the device is connected with the given saved connection.
    fn is_active(&self, device: &str, saved: &str) -> bool {
        self.object(device, DEVICE, "ActiveConnection")
            .is_some_and(|active| {
                self.object(&active, ACTIVE, "Connection").as_deref() == Some(saved)
                    && self.get::<u32>(&active, ACTIVE, "State").ok() == Some(ACTIVATED)
            })
    }

    /// The first attempt can fail while the device leaves the camera, and
    /// NetworkManager may reconnect by itself in the meantime.
    fn return_to(&self, device: &str, saved: &str) -> bool {
        let deadline = Instant::now() + RETURN_TIMEOUT;
        loop {
            if self.is_active(device, saved) {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            if let Ok(active) = self.activate(saved, device) {
                let _ = self.wait_until_active(&active, remaining);
            }
            if !self.is_active(device, saved) {
                self.scan(device);
                sleep(POLL);
            }
        }
    }
}

pub fn networks() -> Result<Networks> {
    let manager = Manager::new()?;
    let mut current = None;
    let mut cameras: Vec<Network> = Vec::new();
    for device in manager.wifi_devices()? {
        manager.scan(&device);
        let joined = manager.joined(&device);
        for (name, _) in manager.visible(&device) {
            if is_camera(&name) && !cameras.iter().any(|camera| camera.name == name) {
                cameras.push(Network {
                    saved: manager.saved(&device, &name).is_some(),
                    joined: joined.as_ref() == Some(&name),
                    name,
                });
            }
        }
        current = current.or(joined.filter(|name| !is_camera(name)));
    }
    cameras.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Networks { current, cameras })
}

/// Runs `action` on a camera's network, then returns to the previous one.
/// The second value is a warning if this computer could not return.
pub fn on_network<T>(
    name: &str,
    password: Option<&str>,
    action: impl FnOnce() -> Result<T>,
) -> (Result<T>, Option<String>) {
    let manager = match Manager::new() {
        Ok(manager) => manager,
        Err(error) => return (Err(error), None),
    };
    let found = manager.wifi_devices().map(|devices| {
        devices.into_iter().find_map(|device| {
            let (_, point) = manager
                .visible(&device)
                .into_iter()
                .find(|(visible, _)| visible == name)?;
            Some((device, point))
        })
    });
    let (device, point) = match found {
        Ok(Some(found)) => found,
        Ok(None) => {
            let error = anyhow!("{name} is no longer in range. Check that the camera is on");
            return (Err(error), None);
        }
        Err(error) => return (Err(error), None),
    };
    if manager.joined(&device).as_deref() == Some(name) {
        return (action(), None);
    }

    let previous = manager
        .object(&device, DEVICE, "ActiveConnection")
        .and_then(|active| {
            let saved = manager.object(&active, ACTIVE, "Connection")?;
            let id = manager.get::<String>(&active, ACTIVE, "Id").ok()?;
            Some((saved, id))
        });
    let joined = match (password, manager.saved(&device, name)) {
        (Some(password), _) => manager.join_once(name, password, &device, &point),
        (None, Some(saved)) => manager.activate(&saved, &device),
        (None, None) => return (Err(anyhow!("Enter the password for {name}")), None),
    };
    let result = joined
        .as_ref()
        .map_err(|error| anyhow!("{error:#}"))
        .and_then(|active| manager.wait_until_active(active, JOIN_TIMEOUT))
        .with_context(|| format!("Could not join {name}"))
        .and_then(|()| action());

    let warning = match previous {
        Some((saved, id)) => (!manager.return_to(&device, &saved))
            .then(|| format!("Could not reconnect to {id}. Reconnect from your Wi-Fi settings.")),
        None => {
            // There was no Wi-Fi connection before, so leave the camera's.
            if let Ok(active) = joined {
                let _: Result<(), _> = manager
                    .connection
                    .with_proxy(SERVICE, ROOT, CALL_TIMEOUT)
                    .method_call(SERVICE, "DeactivateConnection", (active,));
            }
            None
        }
    };
    (result, warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_camera_networks() {
        assert!(is_camera("ONE X 1A2B3C.OSC"));
        assert!(!is_camera("Home"));
    }

    /// Lists nearby cameras without changing the connection.
    #[test]
    #[ignore = "requires NetworkManager and Wi-Fi"]
    fn lists_networks() {
        println!("{:?}", networks().unwrap());
    }

    /// Switches networks. Set ORBIT_CAMERA_WIFI to the camera's network name.
    #[test]
    #[ignore = "leaves the current Wi-Fi network; set ORBIT_CAMERA_WIFI"]
    fn sets_the_clock_and_returns() {
        let name = std::env::var("ORBIT_CAMERA_WIFI").expect("set ORBIT_CAMERA_WIFI");
        let password = std::env::var("ORBIT_CAMERA_PASSWORD").ok();
        let offset = std::env::var("ORBIT_UTC_OFFSET").map_or(0, |value| value.parse().unwrap());
        let start = Instant::now();
        let (result, warning) = on_network(&name, password.as_deref(), || {
            crate::camera_clock::sync(crate::camera_clock::DEFAULT_ADDRESS.parse()?, offset)
        });
        println!("{result:?} {warning:?} {:?}", start.elapsed());
        result.unwrap();
        assert!(warning.is_none());
    }
}
