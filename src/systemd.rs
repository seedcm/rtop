//! Read-only systemd unit inventory over D-Bus.
//!
//! Service actions still go through systemctl. This module only replaces the
//! read path (list-units/list-unit-files), which is safe and has a fallback.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::ptr;

use crate::model::{ServiceInfo, ServiceScope};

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
const DBUS_BUS_SESSION: c_int = 2;
const DBUS_TYPE_STRING: c_int = 's' as c_int;
const DBUS_TYPE_STRUCT: c_int = 'r' as c_int;
const DBUS_TYPE_ARRAY: c_int = 'a' as c_int;

const DESTINATION: &CStr = c"org.freedesktop.systemd1";
const PATH: &CStr = c"/org/freedesktop/systemd1";
const INTERFACE: &CStr = c"org.freedesktop.systemd1.Manager";

/// List units via D-Bus. Returns Err so callers can fall back to systemctl.
pub fn list_units(scope: ServiceScope) -> Result<Vec<ServiceInfo>, String> {
    let file_states = list_unit_files(scope).unwrap_or_default();
    let reply = call(scope, c"ListUnits", DBUS_TYPE_ARRAY)?;
    let mut services = parse_units(&reply, scope)?;
    for service in &mut services {
        service.unit_file_state = file_states.get(&service.name).cloned();
    }
    Ok(services)
}

fn list_unit_files(scope: ServiceScope) -> Result<HashMap<String, String>, String> {
    let reply = call(scope, c"ListUnitFiles", DBUS_TYPE_ARRAY)?;
    parse_unit_files(&reply)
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

fn call(scope: ServiceScope, method: &CStr, expected: c_int) -> Result<Reply, String> {
    let mut error = DBusError {
        name: ptr::null(),
        message: ptr::null(),
        dummy: 0,
        padding: ptr::null_mut(),
    };
    unsafe { dbus_error_init(&mut error) };
    let bus = if scope == ServiceScope::User {
        DBUS_BUS_SESSION
    } else {
        DBUS_BUS_SYSTEM
    };
    let connection = unsafe { dbus_bus_get(bus, &mut error) };
    if connection.is_null() {
        let message = dbus_error_message(&error);
        unsafe { dbus_error_free(&mut error) };
        return Err(message);
    }
    let message = unsafe {
        dbus_message_new_method_call(
            DESTINATION.as_ptr(),
            PATH.as_ptr(),
            INTERFACE.as_ptr(),
            method.as_ptr(),
        )
    };
    if message.is_null() {
        unsafe {
            dbus_connection_unref(connection);
            dbus_error_free(&mut error);
        }
        return Err("cannot allocate D-Bus method call".into());
    }
    let response =
        unsafe { dbus_connection_send_with_reply_and_block(connection, message, 3000, &mut error) };
    unsafe {
        dbus_message_unref(message);
        dbus_connection_unref(connection);
    }
    if response.is_null() {
        let message = dbus_error_message(&error);
        unsafe { dbus_error_free(&mut error) };
        return Err(message);
    }
    unsafe { dbus_error_free(&mut error) };
    let mut iter = MessageIter([0u8; 128]);
    if unsafe { dbus_message_iter_init(response, &mut iter) } == 0
        || unsafe { dbus_message_iter_get_arg_type(&mut iter) } != expected
    {
        unsafe { dbus_message_unref(response) };
        return Err("unexpected systemd D-Bus reply".into());
    }
    Ok(Reply {
        message: response,
        iter,
    })
}

fn parse_units(reply: &Reply, scope: ServiceScope) -> Result<Vec<ServiceInfo>, String> {
    let mut services = Vec::new();
    let mut root = MessageIter([0u8; 128]);
    root.0.copy_from_slice(&reply.iter.0);
    let mut array = MessageIter([0u8; 128]);
    unsafe { dbus_message_iter_recurse(&mut root, &mut array) };
    while unsafe { dbus_message_iter_get_arg_type(&mut array) } == DBUS_TYPE_STRUCT {
        let mut entry = MessageIter([0u8; 128]);
        unsafe { dbus_message_iter_recurse(&mut array, &mut entry) };
        let mut fields = Vec::new();
        for _ in 0..6 {
            if unsafe { dbus_message_iter_get_arg_type(&mut entry) } != DBUS_TYPE_STRING {
                break;
            }
            fields.push(iter_string(&mut entry).unwrap_or_default());
            unsafe { dbus_message_iter_next(&mut entry) };
        }
        if fields.len() >= 5
            && let Some(name) = fields[0].strip_suffix(".service")
        {
            services.push(ServiceInfo {
                name: name.to_string(),
                description: fields[1].clone(),
                load_state: fields[2].clone(),
                active_state: fields[3].clone(),
                sub_state: fields[4].clone(),
                unit_file_state: None,
                scope,
            });
        }
        if unsafe { dbus_message_iter_next(&mut array) } == 0 {
            break;
        }
    }
    Ok(services)
}

fn parse_unit_files(reply: &Reply) -> Result<HashMap<String, String>, String> {
    let mut map = HashMap::new();
    let mut root = MessageIter([0u8; 128]);
    root.0.copy_from_slice(&reply.iter.0);
    let mut array = MessageIter([0u8; 128]);
    unsafe { dbus_message_iter_recurse(&mut root, &mut array) };
    while unsafe { dbus_message_iter_get_arg_type(&mut array) } == DBUS_TYPE_STRUCT {
        let mut entry = MessageIter([0u8; 128]);
        unsafe { dbus_message_iter_recurse(&mut array, &mut entry) };
        let name = iter_string(&mut entry).unwrap_or_default();
        unsafe { dbus_message_iter_next(&mut entry) };
        let state = iter_string(&mut entry).unwrap_or_default();
        let name = std::path::Path::new(&name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&name);
        if let Some(name) = name.strip_suffix(".service") {
            map.insert(name.to_string(), state);
        }
        if unsafe { dbus_message_iter_next(&mut array) } == 0 {
            break;
        }
    }
    Ok(map)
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

fn dbus_error_message(error: &DBusError) -> String {
    if error.name.is_null() && error.message.is_null() {
        return "D-Bus call failed".into();
    }
    let name = if error.name.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(error.name) }
            .to_string_lossy()
            .into_owned()
    };
    let message = if error.message.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(error.message) }
            .to_string_lossy()
            .into_owned()
    };
    format!("D-Bus {name}: {message}")
}
