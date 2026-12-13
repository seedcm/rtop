//! Read-only NetworkManager inventory over D-Bus.
//!
//! Writes still use nmcli. This module only replaces read paths and returns
//! None on any protocol/permission failure so callers can fall back safely.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::ptr;

use crate::netops::NetworkDetails;

#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_error_init(error: *mut DBusError);
    fn dbus_error_free(error: *mut DBusError);
    fn dbus_bus_get(kind: c_int, error: *mut DBusError) -> *mut DBusConnection;
    fn dbus_connection_unref(connection: *mut DBusConnection);
    fn dbus_message_new_method_call(
        destination: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        method: *const c_char,
    ) -> *mut DBusMessage;
    fn dbus_connection_send_with_reply_and_block(
        connection: *mut DBusConnection,
        message: *mut DBusMessage,
        timeout_milliseconds: c_int,
        error: *mut DBusError,
    ) -> *mut DBusMessage;
    fn dbus_message_unref(message: *mut DBusMessage);
    fn dbus_message_iter_init(message: *mut DBusMessage, iter: *mut MessageIter) -> c_int;
    fn dbus_message_iter_init_append(message: *mut DBusMessage, iter: *mut MessageIter);
    fn dbus_message_iter_append_basic(
        iter: *mut MessageIter,
        kind: c_int,
        value: *const c_void,
    ) -> c_int;
    fn dbus_message_iter_get_arg_type(iter: *mut MessageIter) -> c_int;
    fn dbus_message_iter_recurse(iter: *mut MessageIter, sub: *mut MessageIter);
    fn dbus_message_iter_next(iter: *mut MessageIter) -> c_int;
    fn dbus_message_iter_get_basic(iter: *mut MessageIter, value: *mut c_void);
}

#[repr(C)]
struct DBusError {
    name: *const c_char,
    message: *const c_char,
    dummy: c_uint,
    padding: *mut c_void,
}
#[repr(C)]
struct DBusConnection {
    _private: [u8; 0],
}
#[repr(C)]
struct DBusMessage {
    _private: [u8; 0],
}
#[repr(C, align(8))]
struct MessageIter([u8; 128]);

const DBUS_BUS_SYSTEM: c_int = 1;
const DBUS_TYPE_STRING: c_int = 's' as c_int;
const DBUS_TYPE_OBJECT_PATH: c_int = 'o' as c_int;
const DBUS_TYPE_UINT32: c_int = 'u' as c_int;
const DBUS_TYPE_ARRAY: c_int = 'a' as c_int;
const DBUS_TYPE_DICT_ENTRY: c_int = 'e' as c_int;

const DEST: &CStr = c"org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const MANAGER: &CStr = c"org.freedesktop.NetworkManager";
const DEVICE: &CStr = c"org.freedesktop.NetworkManager.Device";
const CONNECTION: &CStr = c"org.freedesktop.NetworkManager.Connection.Active";
const IP4: &CStr = c"org.freedesktop.NetworkManager.IP4Config";
const IP6: &CStr = c"org.freedesktop.NetworkManager.IP6Config";
const PROPERTIES: &CStr = c"org.freedesktop.DBus.Properties";

/// Read one interface's details, or None for fallback.
pub fn inspect(interface: &str) -> Option<NetworkDetails> {
    let device = device_path(interface)?;
    let props = get_all(&device, DEVICE)?;
    let state = props.u32("State").unwrap_or(0);
    let connection = props
        .object("ActiveConnection")
        .and_then(|path| get_all(&path, CONNECTION))
        .and_then(|props| props.string("Id"));
    let mut details = NetworkDetails {
        interface: interface.to_string(),
        connection,
        state: format!("{state} ({})", state_label(state)),
        mtu: props.u32("Mtu").map(u64::from),
        ..Default::default()
    };
    if let Some(path) = props.object("Ip4Config")
        && let Some(ip) = get_all(&path, IP4)
    {
        details.gateway = ip.string("Gateway").filter(|value| !value.is_empty());
        details.dns.extend(ip.addresses("NameserverData"));
        details.addresses.extend(ip.addresses("AddressData"));
    }
    if let Some(path) = props.object("Ip6Config")
        && let Some(ip) = get_all(&path, IP6)
    {
        details.addresses.extend(ip.addresses("AddressData"));
    }
    Some(details)
}

pub fn connection_name(interface: &str) -> Option<String> {
    let device = device_path(interface)?;
    let props = get_all(&device, DEVICE)?;
    props
        .object("ActiveConnection")
        .and_then(|path| get_all(&path, CONNECTION))
        .and_then(|props| props.string("Id"))
}

pub fn interfaces() -> Vec<String> {
    let Ok(reply) = call(ROOT, MANAGER, c"GetDevices", None) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    let mut root = MessageIter([0u8; 128]);
    root.0.copy_from_slice(&reply.iter.0);
    let mut array = MessageIter([0u8; 128]);
    unsafe { dbus_message_iter_recurse(&mut root, &mut array) };
    while unsafe { dbus_message_iter_get_arg_type(&mut array) } == DBUS_TYPE_OBJECT_PATH {
        if let Some(path) = iter_string(&mut array)
            && let Some(props) = get_all(&path, DEVICE)
            && let Some(name) = props.string("Interface")
        {
            paths.push(name);
        }
        if unsafe { dbus_message_iter_next(&mut array) } == 0 {
            break;
        }
    }
    paths
}

fn device_path(interface: &str) -> Option<String> {
    let reply = call(ROOT, MANAGER, c"GetDeviceByIpIface", Some(interface)).ok()?;
    let mut root = MessageIter([0u8; 128]);
    root.0.copy_from_slice(&reply.iter.0);
    iter_string(&mut root)
}

#[derive(Default)]
struct Props {
    strings: HashMap<String, String>,
    numbers: HashMap<String, u32>,
    objects: HashMap<String, String>,
    arrays: HashMap<String, Vec<String>>,
}

impl Props {
    fn string(&self, key: &str) -> Option<String> {
        self.strings.get(key).cloned()
    }
    fn u32(&self, key: &str) -> Option<u32> {
        self.numbers.get(key).copied()
    }
    fn object(&self, key: &str) -> Option<String> {
        self.objects.get(key).cloned()
    }
    fn addresses(&self, key: &str) -> Vec<String> {
        self.arrays.get(key).cloned().unwrap_or_default()
    }
}

fn get_all(path: &str, interface: &CStr) -> Option<Props> {
    let reply = call(
        path,
        PROPERTIES,
        c"GetAll",
        Some(&interface.to_string_lossy()),
    )
    .ok()?;
    let mut root = MessageIter([0u8; 128]);
    root.0.copy_from_slice(&reply.iter.0);
    let mut array = MessageIter([0u8; 128]);
    unsafe { dbus_message_iter_recurse(&mut root, &mut array) };
    let mut props = Props::default();
    while unsafe { dbus_message_iter_get_arg_type(&mut array) } == DBUS_TYPE_DICT_ENTRY {
        let mut entry = MessageIter([0u8; 128]);
        unsafe { dbus_message_iter_recurse(&mut array, &mut entry) };
        let key = iter_string(&mut entry)?;
        if unsafe { dbus_message_iter_next(&mut entry) } == 0 {
            break;
        }
        let mut variant = MessageIter([0u8; 128]);
        unsafe { dbus_message_iter_recurse(&mut entry, &mut variant) };
        match unsafe { dbus_message_iter_get_arg_type(&mut variant) } {
            DBUS_TYPE_STRING | DBUS_TYPE_OBJECT_PATH => {
                if let Some(value) = iter_string(&mut variant) {
                    if key == "ActiveConnection" || key == "Ip4Config" || key == "Ip6Config" {
                        props.objects.insert(key, value);
                    } else {
                        props.strings.insert(key, value);
                    }
                }
            }
            DBUS_TYPE_UINT32 => {
                props.numbers.insert(key, iter_u32(&mut variant)?);
            }
            DBUS_TYPE_ARRAY => {
                let values = parse_address_array(&mut variant);
                props.arrays.insert(key, values);
            }
            _ => {}
        }
        if unsafe { dbus_message_iter_next(&mut array) } == 0 {
            break;
        }
    }
    Some(props)
}

fn parse_address_array(iter: &mut MessageIter) -> Vec<String> {
    let mut array = MessageIter([0u8; 128]);
    unsafe { dbus_message_iter_recurse(iter, &mut array) };
    parse_address_container(&mut array)
}

fn parse_address_container(array: &mut MessageIter) -> Vec<String> {
    let mut values = Vec::new();
    while unsafe { dbus_message_iter_get_arg_type(array) } != 0 {
        match unsafe { dbus_message_iter_get_arg_type(array) } {
            DBUS_TYPE_ARRAY => {
                let mut nested = MessageIter([0u8; 128]);
                unsafe { dbus_message_iter_recurse(array, &mut nested) };
                values.extend(parse_address_container(&mut nested));
            }
            DBUS_TYPE_DICT_ENTRY => {
                let mut entry = MessageIter([0u8; 128]);
                unsafe { dbus_message_iter_recurse(array, &mut entry) };
                let key = iter_string(&mut entry).unwrap_or_default();
                if unsafe { dbus_message_iter_next(&mut entry) } != 0 && key == "address" {
                    let mut variant = MessageIter([0u8; 128]);
                    unsafe { dbus_message_iter_recurse(&mut entry, &mut variant) };
                    if let Some(value) = iter_string(&mut variant) {
                        values.push(value);
                    }
                }
            }
            _ => {}
        }
        if unsafe { dbus_message_iter_next(array) } == 0 {
            break;
        }
    }
    values
}

struct Reply {
    message: *mut DBusMessage,
    iter: MessageIter,
}
impl Drop for Reply {
    fn drop(&mut self) {
        unsafe { dbus_message_unref(self.message) };
    }
}

fn call(path: &str, interface: &CStr, method: &CStr, arg: Option<&str>) -> Result<Reply, ()> {
    let mut error = DBusError {
        name: ptr::null(),
        message: ptr::null(),
        dummy: 0,
        padding: ptr::null_mut(),
    };
    unsafe { dbus_error_init(&mut error) };
    let connection = unsafe { dbus_bus_get(DBUS_BUS_SYSTEM, &mut error) };
    if connection.is_null() {
        unsafe { dbus_error_free(&mut error) };
        return Err(());
    }
    let path = std::ffi::CString::new(path).map_err(|_| ())?;
    let message = unsafe {
        dbus_message_new_method_call(
            DEST.as_ptr(),
            path.as_ptr(),
            interface.as_ptr(),
            method.as_ptr(),
        )
    };
    if message.is_null() {
        unsafe { dbus_connection_unref(connection) };
        return Err(());
    }
    if let Some(value) = arg {
        let Ok(value) = std::ffi::CString::new(value) else {
            unsafe {
                dbus_message_unref(message);
                dbus_connection_unref(connection);
            }
            return Err(());
        };
        let mut iter = MessageIter([0u8; 128]);
        unsafe { dbus_message_iter_init_append(message, &mut iter) };
        let pointer = value.as_ptr();
        unsafe {
            dbus_message_iter_append_basic(
                &mut iter,
                DBUS_TYPE_STRING,
                &pointer as *const _ as *const c_void,
            )
        };
        // Keep the CString alive until the call is sent.
        let response = unsafe {
            dbus_connection_send_with_reply_and_block(connection, message, 3000, &mut error)
        };
        unsafe {
            dbus_message_unref(message);
            dbus_connection_unref(connection);
            dbus_error_free(&mut error);
        }
        return finish(response);
    }
    let response =
        unsafe { dbus_connection_send_with_reply_and_block(connection, message, 3000, &mut error) };
    unsafe {
        dbus_message_unref(message);
        dbus_connection_unref(connection);
        dbus_error_free(&mut error);
    }
    finish(response)
}

fn finish(response: *mut DBusMessage) -> Result<Reply, ()> {
    if response.is_null() {
        return Err(());
    }
    let mut iter = MessageIter([0u8; 128]);
    if unsafe { dbus_message_iter_init(response, &mut iter) } == 0 {
        unsafe { dbus_message_unref(response) };
        return Err(());
    }
    Ok(Reply {
        message: response,
        iter,
    })
}

fn iter_string(iter: &mut MessageIter) -> Option<String> {
    let mut value: *const c_char = ptr::null();
    unsafe { dbus_message_iter_get_basic(iter, &mut value as *mut _ as *mut c_void) };
    if value.is_null() {
        None
    } else {
        Some(
            unsafe { CStr::from_ptr(value) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

fn iter_u32(iter: &mut MessageIter) -> Option<u32> {
    let mut value: u32 = 0;
    unsafe { dbus_message_iter_get_basic(iter, &mut value as *mut _ as *mut c_void) };
    Some(value)
}

fn state_label(state: u32) -> &'static str {
    match state {
        10 => "unmanaged",
        20 => "unavailable",
        30 => "disconnected",
        40 => "prepare",
        50 => "config",
        60 => "need-auth",
        70 => "ip-config",
        80 => "ip-check",
        90 => "secondaries",
        100 => "activated",
        110 => "deactivating",
        120 => "failed",
        _ => "unknown",
    }
}
