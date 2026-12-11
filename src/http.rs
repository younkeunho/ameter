//! HTTPS requests through WinHTTP: the system's TLS and proxy settings, no extra dependencies.

use crate::util::wide;
use std::ffi::c_void;
use std::time::Duration;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    ERROR_WINHTTP_TIMEOUT, INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

/// Larger bodies are refused; the replies ameter reads are a few KiB.
const MAX_BODY: usize = 1024 * 1024;

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// A WinHTTP handle, closed on drop.
struct Handle(*mut c_void);

impl Handle {
    /// Wraps a handle just returned by WinHTTP; a null one is the call's error.
    fn new(raw: *mut c_void) -> Result<Handle, String> {
        if raw.is_null() { Err(last_error()) } else { Ok(Handle(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn last_error() -> String {
    match unsafe { GetLastError() } {
        ERROR_WINHTTP_TIMEOUT => "응답 시간 초과".into(),
        code => format!("네트워크 오류 {code}"),
    }
}

/// `GET https://{host}{path}` with extra request headers. `timeout` bounds each phase (name
/// resolution, connect, send, receive).
pub fn get(host: &str, path: &str, headers: &[(&str, &str)], timeout: Duration) -> Result<Response, String> {
    send("GET", host, path, headers, &[], timeout)
}

/// `POST https://{host}{path}` with `body`; the content type goes in `headers`.
pub fn post(host: &str, path: &str, headers: &[(&str, &str)], body: &[u8], timeout: Duration) -> Result<Response, String> {
    send("POST", host, path, headers, body, timeout)
}

fn send(verb: &str, host: &str, path: &str, headers: &[(&str, &str)], body: &[u8], timeout: Duration) -> Result<Response, String> {
    let agent = wide(&format!("ameter/{}", crate::VERSION));
    let host = wide(host);
    let verb = wide(verb);
    let object = wide(path);
    let header_text = wide(&headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect::<String>());
    let body_len = u32::try_from(body.len()).map_err(|_| "요청이 너무 큽니다".to_string())?;
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    // Handles drop in reverse order: request, connection, session.
    let session =
        Handle::new(unsafe { WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0) })?;
    unsafe { WinHttpSetTimeouts(session.0, ms, ms, ms, ms) };
    let connection = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) })?;
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            object.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    let optional = if body.is_empty() { std::ptr::null() } else { body.as_ptr().cast() };
    // u32::MAX: the header text is NUL-terminated.
    let sent = unsafe { WinHttpSendRequest(request.0, header_text.as_ptr(), u32::MAX, optional, body_len, body_len, 0) };
    if sent == 0 || unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(last_error());
    }

    let mut status: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    let queried = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if queried == 0 {
        return Err(last_error());
    }

    let mut reply = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let mut read = 0u32;
        if unsafe { WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read) } == 0 {
            return Err(last_error());
        }
        if read == 0 {
            break;
        }
        reply.extend_from_slice(&chunk[..read as usize]);
        if reply.len() > MAX_BODY {
            return Err("응답이 너무 큽니다".into());
        }
    }
    Ok(Response { status: status as u16, body: reply })
}
