// SPDX-License-Identifier: MPL-2.0
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub name: String,
    pub device_model: Option<String>,
    pub photo_camera_model: Option<String>,
    pub mount_path: Option<String>,
    pub browse_path: Option<String>,
    pub device_path: Option<String>,
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use dbus::{
        arg::{PropMap, prop_cast},
        blocking::{Connection, LocalConnection, stdintf::org_freedesktop_dbus::ObjectManager},
        message::MatchRule,
    };
    use std::{
        cell::Cell,
        collections::{HashMap, HashSet},
        fs,
        path::{Path, PathBuf},
        rc::Rc,
        thread,
        time::{Duration, Instant},
    };
    use tauri::Emitter;

    const UDISKS: &str = "org.freedesktop.UDisks2";
    const ROOT: &str = "/org/freedesktop/UDisks2";
    const BLOCK: &str = "org.freedesktop.UDisks2.Block";
    const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
    const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
    const MOUNTINFO: &str = "/proc/self/mountinfo";
    const QUERY_TIMEOUT: Duration = Duration::from_secs(2);

    type Objects = HashMap<dbus::Path<'static>, HashMap<String, PropMap>>;

    #[derive(Debug)]
    struct Volume {
        device_path: String,
        name: String,
        model: Option<String>,
        mount_paths: Vec<String>,
    }

    fn flag(properties: &PropMap, name: &str) -> bool {
        prop_cast::<bool>(properties, name)
            .copied()
            .unwrap_or(false)
    }

    fn label<'a>(properties: &'a PropMap, name: &str) -> Option<&'a str> {
        prop_cast::<String>(properties, name)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    fn removable_volumes(objects: &Objects) -> Vec<Volume> {
        objects
            .iter()
            .filter_map(|(path, interfaces)| {
                let block = interfaces.get(BLOCK)?;
                let filesystem = interfaces.get(FILESYSTEM)?;
                let drive_path = prop_cast::<dbus::Path<'static>>(block, "Drive")?;
                let drive = objects.get(drive_path)?.get(DRIVE)?;
                if flag(block, "HintIgnore")
                    || !(matches!(label(drive, "ConnectionBus"), Some("usb" | "sd" | "mmc"))
                        || flag(drive, "Removable")
                        || flag(drive, "MediaRemovable"))
                {
                    return None;
                }
                // MountPoints is an array of NUL-terminated byte strings on D-Bus.
                let mount_paths = filesystem
                    .get("MountPoints")?
                    .0
                    .as_iter()?
                    .filter_map(|value| {
                        let bytes: Vec<u8> = value
                            .as_iter()?
                            .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                            .collect::<Option<_>>()?;
                        let path =
                            String::from_utf8(bytes.strip_suffix(&[0]).unwrap_or(&bytes).to_vec())
                                .ok()?;
                        (!path.is_empty()).then_some(path)
                    })
                    .collect();
                let name = label(block, "IdLabel")
                    .or_else(|| label(drive, "Model"))
                    .unwrap_or_else(|| path.rsplit('/').next().unwrap_or("Removable storage"))
                    .to_owned();
                let model = match (label(drive, "Vendor"), label(drive, "Model")) {
                    (Some(vendor), Some(model))
                        if !model
                            .to_ascii_lowercase()
                            .starts_with(&vendor.to_ascii_lowercase()) =>
                    {
                        Some(format!("{vendor} {model}"))
                    }
                    (_, Some(model)) => Some(model.to_owned()),
                    (vendor, None) => vendor.map(str::to_owned),
                };
                Some(Volume {
                    device_path: path.to_string(),
                    name,
                    model,
                    mount_paths,
                })
            })
            .collect()
    }

    fn volumes(connection: &Connection) -> Result<Vec<Volume>, dbus::Error> {
        let objects = connection
            .with_proxy(UDISKS, ROOT, QUERY_TIMEOUT)
            .get_managed_objects()?;
        Ok(removable_volumes(&objects))
    }

    // mountinfo escapes whitespace and backslashes with octal sequences.
    fn decode_mount_path(value: &str) -> String {
        value
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\")
    }

    fn camera_folder(path: &Path) -> (PathBuf, bool) {
        let dcim = path.join("DCIM");
        let camera = dcim.join("Camera01");
        if camera.is_dir() {
            (camera, true)
        } else if dcim.is_dir() {
            (dcim, false)
        } else {
            (path.to_path_buf(), false)
        }
    }

    fn discover_sources(mountinfo: &str, volumes: &[Volume]) -> Vec<Source> {
        let mounted_volumes: HashMap<_, _> = volumes
            .iter()
            .flat_map(|volume| volume.mount_paths.iter().map(move |path| (path, volume)))
            .collect();
        let mut sources = Vec::new();
        let mut seen = HashSet::new();
        for line in mountinfo.lines() {
            let fields: Vec<_> = line.split_whitespace().take(5).collect();
            if fields.len() != 5 {
                continue;
            }
            let mount_path = decode_mount_path(fields[4]);
            let path = Path::new(&mount_path);
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let volume = mounted_volumes.get(&mount_path);
            if !path.starts_with("/run/media") && !path.starts_with("/media") && volume.is_none() {
                continue;
            }
            if !seen.insert(mount_path.clone()) {
                continue;
            }
            // Keep inaccessible mounts in the list so opening one can report
            // a permission error. The mount ID detects replacement at the same path.
            let (browse_path, is_camera) = camera_folder(path);
            sources.push(Source {
                id: format!("mount:{}:{}:{mount_path}", fields[0], fields[2]),
                name: if is_camera {
                    format!("Camera ({name})")
                } else {
                    name.to_owned()
                },
                device_model: volume.and_then(|volume| volume.model.clone()),
                photo_camera_model: (browse_path != path)
                    .then(|| crate::library::sample_insp_camera_model(&browse_path))
                    .flatten(),
                mount_path: Some(mount_path),
                browse_path: Some(browse_path.to_string_lossy().into_owned()),
                device_path: None,
            });
        }
        for volume in volumes
            .iter()
            .filter(|volume| volume.mount_paths.is_empty())
        {
            sources.push(Source {
                id: volume.device_path.clone(),
                name: volume.name.clone(),
                device_model: volume.model.clone(),
                photo_camera_model: None,
                mount_path: None,
                browse_path: None,
                device_path: Some(volume.device_path.clone()),
            });
        }
        sources.sort_by_cached_key(|source| (source.name.to_lowercase(), source.id.clone()));
        sources
    }

    pub fn sources() -> Result<Vec<Source>, String> {
        // UDisks2 enriches mountinfo with USB filesystems that are not yet
        // mounted and removable drives mounted outside the desktop defaults.
        let volumes = Connection::new_system()
            .and_then(|connection| volumes(&connection))
            .unwrap_or_default();
        let mountinfo = fs::read_to_string(MOUNTINFO).map_err(|error| error.to_string())?;
        Ok(discover_sources(&mountinfo, &volumes))
    }

    pub fn mount_device(device_path: String) -> Result<String, String> {
        let connection = Connection::new_system().map_err(|error| error.to_string())?;
        let volume = volumes(&connection)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|volume| volume.device_path == device_path)
            .ok_or("The removable device is no longer available.")?;
        let mount_path = if let Some(path) = volume.mount_paths.first() {
            path.clone()
        } else {
            // UDisks2 handles user authorization and selects the mount directory.
            let (path,): (String,) = connection
                .with_proxy(UDISKS, device_path, Duration::from_secs(120))
                .method_call(FILESYSTEM, "Mount", (PropMap::new(),))
                .map_err(|error| format!("Could not mount {}: {error}", volume.name))?;
            path
        };
        Ok(camera_folder(Path::new(&mount_path))
            .0
            .to_string_lossy()
            .into_owned())
    }

    fn subscribe(dirty: &Rc<Cell<bool>>) -> Result<LocalConnection, dbus::Error> {
        let connection = LocalConnection::new_system()?;
        for member in ["InterfacesAdded", "InterfacesRemoved"] {
            let dirty = dirty.clone();
            connection.add_match(
                MatchRule::new_signal("org.freedesktop.DBus.ObjectManager", member)
                    .with_sender(UDISKS)
                    .with_path(ROOT),
                move |(): (), _, _| {
                    dirty.set(true);
                    true
                },
            )?;
        }
        let changed = dirty.clone();
        connection.add_match(
            MatchRule::new_signal("org.freedesktop.DBus.Properties", "PropertiesChanged")
                .with_sender(UDISKS)
                .with_namespaced_path(ROOT),
            move |(interface, properties, invalidated): (String, PropMap, Vec<String>), _, _| {
                if interface == FILESYSTEM
                    || (interface == DRIVE
                        && ["Vendor", "Model"].iter().any(|key| {
                            properties.contains_key(*key)
                                || invalidated.iter().any(|value| value == key)
                        }))
                    || (interface == BLOCK
                        && ["IdLabel", "HintIgnore"].iter().any(|key| {
                            properties.contains_key(*key)
                                || invalidated.iter().any(|value| value == key)
                        }))
                {
                    changed.set(true);
                }
                true
            },
        )?;
        let changed = dirty.clone();
        connection.add_match(
            MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged")
                .with_sender("org.freedesktop.DBus"),
            move |(name, _, _): (String, String, String), _, _| {
                if name == UDISKS {
                    changed.set(true);
                }
                true
            },
        )?;
        Ok(connection)
    }

    pub fn watch(app: tauri::AppHandle) {
        thread::spawn(move || {
            let dirty = Rc::new(Cell::new(true));
            let mut connection = subscribe(&dirty).ok();
            let mut previous_mountinfo = fs::read_to_string(MOUNTINFO).ok();
            let mut last_check = Instant::now();
            let mut last_retry = Instant::now();

            loop {
                // The system bus wakes this thread immediately on UDisks2 events.
                // Check mountinfo as well for manual mounts and systems without UDisks2.
                if let Some(bus) = &connection {
                    if bus.process(Duration::from_millis(500)).is_err() {
                        connection = None;
                        dirty.set(true);
                        last_retry = Instant::now();
                    }
                } else {
                    thread::sleep(Duration::from_millis(500));
                    if last_retry.elapsed() >= Duration::from_secs(5) {
                        connection = subscribe(&dirty).ok();
                        last_retry = Instant::now();
                        dirty.set(true);
                    }
                }
                if last_check.elapsed() >= Duration::from_millis(500) {
                    let current_mountinfo = fs::read_to_string(MOUNTINFO).ok();
                    if current_mountinfo != previous_mountinfo {
                        dirty.set(true);
                        previous_mountinfo = current_mountinfo;
                    }
                    last_check = Instant::now();
                }
                if dirty.replace(false) {
                    let _ = app.emit("devices-changed", ());
                }
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn discovers_removable_storage_and_tracks_mount_identity() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("Camera Card");
            fs::create_dir_all(path.join("DCIM/Camera01")).unwrap();
            let mounted = Volume {
                name: "Camera Card".into(),
                model: Some("Card reader".into()),
                device_path: "/camera".into(),
                mount_paths: vec![path.to_string_lossy().into_owned()],
            };
            let unmounted = Volume {
                name: "USB card".into(),
                model: None,
                device_path: "/card".into(),
                mount_paths: vec![],
            };
            let volumes = [mounted, unmounted];
            let mount_path = path.to_string_lossy().replace(' ', "\\040");
            let mountinfo = |id| {
                format!(
                    "{id} 1 8:1 / {mount_path} rw - exfat /dev/sdb1 rw\n1 0 8:2 / / rw - ext4 /dev/sda1 rw"
                )
            };
            let sources = discover_sources(&mountinfo(32), &volumes);
            assert_eq!(sources.len(), 2);
            assert_eq!(sources[0].name, "Camera (Camera Card)");
            assert_eq!(sources[0].device_model.as_deref(), Some("Card reader"));
            assert!(sources[0].photo_camera_model.is_none());
            assert!(
                sources[0]
                    .browse_path
                    .as_ref()
                    .unwrap()
                    .ends_with("/DCIM/Camera01")
            );
            assert_eq!(sources[1].device_path.as_deref(), Some("/card"));
            assert!(sources[1].browse_path.is_none());
            assert_ne!(
                sources[0].id,
                discover_sources(&mountinfo(33), &volumes)[0].id
            );
            assert_eq!(discover_sources("", &volumes).len(), 1);
        }

        #[test]
        fn identifies_only_removable_filesystems_from_udisks() {
            use dbus::arg::Variant;

            let drive = dbus::Path::new("/drive").unwrap();
            let internal = dbus::Path::new("/internal").unwrap();
            let mut objects = Objects::new();
            for (path, bus) in [(drive.clone(), "usb"), (internal.clone(), "nvme")] {
                let mut properties = PropMap::new();
                properties.insert("ConnectionBus".into(), Variant(Box::new(bus.to_owned())));
                properties.insert("Vendor".into(), Variant(Box::new("Ambarell".to_owned())));
                properties.insert(
                    "Model".into(),
                    Variant(Box::new("A9 DSC EVK Platf".to_owned())),
                );
                objects.insert(path, HashMap::from([(DRIVE.into(), properties)]));
            }
            for (path, drive, ignore) in [
                ("/usb", drive.clone(), false),
                ("/ignored", drive.clone(), true),
                ("/internal_disk", internal, false),
            ] {
                let mut block = PropMap::new();
                block.insert("Drive".into(), Variant(Box::new(drive)));
                block.insert("HintIgnore".into(), Variant(Box::new(ignore)));
                block.insert("IdLabel".into(), Variant(Box::new("SD card".to_owned())));
                let mut filesystem = PropMap::new();
                filesystem.insert(
                    "MountPoints".into(),
                    Variant(Box::new(vec![b"/mnt/SD card\0".to_vec()])),
                );
                objects.insert(
                    dbus::Path::new(path).unwrap(),
                    HashMap::from([(BLOCK.into(), block), (FILESYSTEM.into(), filesystem)]),
                );
            }
            // Round-trip through a D-Bus message to exercise decoding the same
            // dynamically typed properties returned by GetManagedObjects.
            let message = dbus::Message::new_signal(ROOT, UDISKS, "Test")
                .unwrap()
                .append1(objects);
            let decoded: Objects = message.read1().unwrap();
            let volumes = removable_volumes(&decoded);
            assert_eq!(volumes.len(), 1);
            assert_eq!(volumes[0].name, "SD card");
            assert_eq!(
                volumes[0].model.as_deref(),
                Some("Ambarell A9 DSC EVK Platf")
            );
            assert_eq!(volumes[0].device_path, "/usb");
            assert_eq!(volumes[0].mount_paths, ["/mnt/SD card"]);
        }

        #[test]
        #[ignore = "requires a mounted Insta360 camera; set ORBIT_CAMERA_MOUNT"]
        fn connected_camera_smoke_test() {
            let mount = std::env::var("ORBIT_CAMERA_MOUNT").expect("set ORBIT_CAMERA_MOUNT");
            let volumes = volumes(&Connection::new_system().unwrap()).unwrap();
            assert!(
                volumes
                    .iter()
                    .any(|volume| volume.mount_paths.contains(&mount))
            );
        }

        #[test]
        fn decodes_mountinfo_escaped_paths() {
            assert_eq!(
                decode_mount_path(r"/run/media/user/Camera\040Card"),
                "/run/media/user/Camera Card"
            );
            assert_eq!(
                decode_mount_path(r"/media/user/Camera\134040"),
                r"/media/user/Camera\040"
            );
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::{mount_device, sources, watch};

#[cfg(not(target_os = "linux"))]
pub fn sources() -> Result<Vec<Source>, String> {
    Ok(Vec::new())
}

#[cfg(not(target_os = "linux"))]
pub fn mount_device(_: String) -> Result<String, String> {
    Err("Device mounting is supported on Linux.".into())
}

#[cfg(not(target_os = "linux"))]
pub fn watch(_: tauri::AppHandle) {}
