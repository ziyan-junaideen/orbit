// SPDX-License-Identifier: MPL-2.0
//! Reads and sets the clock of an Insta360 camera over the camera's own Wi-Fi.
//!
//! USB disk mode exposes only the memory card, so this uses the control
//! connection the phone app makes. Insta360 does not document it. Each packet is
//! a little-endian length (including itself), a packet type and, for commands, a
//! header followed by a Protocol Buffers message.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use time::{OffsetDateTime, PrimitiveDateTime, macros::format_description};

pub const DEFAULT_ADDRESS: &str = "192.168.42.1:6666";

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PACKET: usize = 1 << 20;

const SYNC: &[u8] = b"\x06\x00\x00syNceNdinS";
const COMMAND: &[u8] = &[4, 0, 0];
const HEADER_LENGTH: usize = 12;

const SET_OPTIONS: u16 = 7;
const GET_OPTIONS: u16 = 8;
const OK: u16 = 200;
const ERROR: u16 = 500;

// These option types share their numbers with the fields of the options message.
const LOCAL_TIME: u64 = 12;
const TIME_ZONE: u64 = 13;

/// Despite the protocol calling it local time, the camera keeps UTC and applies
/// the offset itself: the ONE X writes UTC to EXIF and local time to filenames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// Seconds since the Unix epoch.
    pub unix_time: i64,
    /// Seconds east of UTC, or `None` if the camera does not say.
    pub utc_offset: Option<i32>,
}

pub struct Camera {
    stream: TcpStream,
    web_address: SocketAddr,
    sequence: u8,
}

impl Camera {
    pub fn connect(address: SocketAddr) -> Result<Self> {
        let stream = TcpStream::connect_timeout(&address, TIMEOUT)
            .with_context(|| format!("no camera answered at {address}"))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        let mut camera = Self {
            stream,
            web_address: SocketAddr::new(address.ip(), 80),
            sequence: 0,
        };
        camera.send(SYNC)?;
        let deadline = Instant::now() + TIMEOUT;
        while camera.receive(deadline)? != SYNC {}
        Ok(camera)
    }

    /// Returns `None` if the camera does not report its time.
    pub fn clock(&mut self) -> Result<Option<Clock>> {
        let response = self.command(GET_OPTIONS, &option_types())?;
        let mut unix_time = None;
        let mut utc_offset = 0;
        for (field, value) in fields(&response)? {
            let (2, Value::Bytes(options)) = (field, value) else {
                continue;
            };
            for (field, value) in fields(options)? {
                match (field, value) {
                    (LOCAL_TIME, Value::Varint(value)) => unix_time = Some(value as i64),
                    (TIME_ZONE, Value::Varint(value)) => utc_offset = value as i32,
                    _ => {}
                }
            }
        }
        if let Some(unix_time) = unix_time {
            return Ok(Some(Clock {
                unix_time,
                utc_offset: Some(utc_offset),
            }));
        }
        // The ONE X leaves its time out of that reply.
        Ok(web_time(self.web_address).ok().map(|unix_time| Clock {
            unix_time,
            utc_offset: None,
        }))
    }

    pub fn set_clock(&mut self, unix_time: i64, utc_offset: i32) -> Result<()> {
        let mut options = Vec::new();
        push_varint_field(&mut options, LOCAL_TIME, unix_time as u64);
        // Protocol Buffers sign-extends negative int32 values to 64 bits.
        push_varint_field(&mut options, TIME_ZONE, utc_offset as i64 as u64);
        let mut message = option_types();
        push_bytes_field(&mut message, 2, &options);
        self.command(SET_OPTIONS, &message)?;
        Ok(())
    }

    fn command(&mut self, code: u16, message: &[u8]) -> Result<Vec<u8>> {
        self.sequence += 1;
        let sequence = [self.sequence, 0, 0];
        let mut packet = COMMAND.to_vec();
        packet.extend(code.to_le_bytes());
        packet.push(2);
        packet.extend(sequence);
        packet.extend([0x80, 0, 0]);
        packet.extend(message);
        self.send(&packet)?;

        // Skip keep-alives and notifications about battery, storage or capture.
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let packet = self.receive(deadline)?;
            if packet.len() < HEADER_LENGTH
                || !packet.starts_with(COMMAND)
                || packet[6..9] != sequence
            {
                continue;
            }
            let message = &packet[HEADER_LENGTH..];
            match u16::from_le_bytes([packet[3], packet[4]]) {
                OK => return Ok(message.to_vec()),
                ERROR => bail!("the camera refused the request: {}", error_text(message)),
                _ => {}
            }
        }
    }

    fn send(&mut self, payload: &[u8]) -> Result<()> {
        let mut packet = ((payload.len() + 4) as u32).to_le_bytes().to_vec();
        packet.extend(payload);
        self.stream
            .write_all(&packet)
            .context("could not send to the camera")
    }

    fn receive(&mut self, deadline: Instant) -> Result<Vec<u8>> {
        let mut length = [0; 4];
        self.read(&mut length, deadline)?;
        let length = u32::from_le_bytes(length) as usize;
        ensure!(
            (4..=MAX_PACKET).contains(&length),
            "the device sent an unexpected reply"
        );
        let mut payload = vec![0; length - 4];
        self.read(&mut payload, deadline)?;
        Ok(payload)
    }

    fn read(&mut self, mut buffer: &mut [u8], deadline: Instant) -> Result<()> {
        while !buffer.is_empty() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(!remaining.is_zero(), "the camera stopped responding");
            self.stream.set_read_timeout(Some(remaining))?;
            let count = match self.stream.read(buffer) {
                Ok(0) => bail!("the camera closed the connection"),
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error).context("the camera stopped responding"),
            };
            buffer = &mut buffer[count..];
        }
        Ok(())
    }
}

/// Reads the time through Insta360's documented Open Spherical Camera interface.
fn web_time(address: SocketAddr) -> Result<i64> {
    let body = r#"{"name":"camera.getOptions","parameters":{"optionNames":["dateTimeZone"]}}"#;
    let request = format!(
        "POST /osc/commands/execute HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\n\
         Content-Type: application/json;charset=utf-8\r\nX-XSRF-Protected: 1\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        address.ip(),
        body.len()
    );
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(request.as_bytes())?;

    let deadline = Instant::now() + TIMEOUT;
    let mut response = Vec::new();
    let mut buffer = [0; 1024];
    while response.len() < 16 * 1024 {
        if let Some(time) = parse_web_time(&String::from_utf8_lossy(&response)) {
            return Ok(time);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "the camera stopped responding");
        stream.set_read_timeout(Some(remaining))?;
        let count = stream.read(&mut buffer)?;
        ensure!(count > 0, "the camera did not report its time");
        response.extend(&buffer[..count]);
    }
    bail!("the camera did not report its time")
}

/// The ONE X labels this time +08:00 whatever its zone, but the digits are UTC.
fn parse_web_time(response: &str) -> Option<i64> {
    let (_, value) = response.split_once(r#""dateTimeZone":""#)?;
    let format = format_description!("[year]:[month]:[day] [hour]:[minute]:[second]");
    let time = PrimitiveDateTime::parse(value.get(..19)?, format).ok()?;
    Some(time.assume_utc().unix_timestamp())
}

/// Sets the clock to this computer's time and checks that the camera kept it.
/// Returns the camera's new clock, or `None` if it does not report one.
pub fn sync(address: SocketAddr, utc_offset: i32) -> Result<Option<Clock>> {
    let mut camera = Camera::connect(address)?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    camera.set_clock(now, utc_offset)?;
    let clock = camera.clock()?;
    if let Some(clock) = clock {
        ensure!(
            (clock.unix_time - now).abs() <= 10
                && clock.utc_offset.is_none_or(|offset| offset == utc_offset),
            "the camera accepted the new time but did not keep it"
        );
    }
    Ok(clock)
}

/// The `option_types` field that starts both the get and set messages.
fn option_types() -> Vec<u8> {
    let mut message = Vec::new();
    push_bytes_field(&mut message, 1, &[LOCAL_TIME as u8, TIME_ZONE as u8]);
    message
}

fn error_text(message: &[u8]) -> String {
    fields(message)
        .ok()
        .and_then(|fields| {
            fields.into_iter().find_map(|field| match field {
                (2, Value::Bytes(text)) => {
                    Some(String::from_utf8_lossy(text).escape_debug().to_string())
                }
                _ => None,
            })
        })
        .unwrap_or_else(|| "no reason given".into())
}

#[derive(Debug, PartialEq)]
enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed,
}

fn push_varint(output: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        output.push(value as u8 | 0x80);
        value >>= 7;
    }
    output.push(value as u8);
}

fn push_varint_field(output: &mut Vec<u8>, field: u64, value: u64) {
    push_varint(output, field << 3);
    push_varint(output, value);
}

fn push_bytes_field(output: &mut Vec<u8>, field: u64, value: &[u8]) {
    push_varint(output, field << 3 | 2);
    push_varint(output, value.len() as u64);
    output.extend(value);
}

fn take_varint(input: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = input.split_first().context("truncated camera message")?;
        *input = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Ok(value);
        }
    }
    bail!("malformed camera message")
}

fn fields(mut input: &[u8]) -> Result<Vec<(u64, Value<'_>)>> {
    let mut fields = Vec::new();
    while !input.is_empty() {
        let key = take_varint(&mut input)?;
        let length = match key & 7 {
            0 => {
                fields.push((key >> 3, Value::Varint(take_varint(&mut input)?)));
                continue;
            }
            1 => 8,
            2 => take_varint(&mut input)? as usize,
            5 => 4,
            _ => bail!("malformed camera message"),
        };
        let (value, rest) = input
            .split_at_checked(length)
            .context("truncated camera message")?;
        input = rest;
        let value = if key & 7 == 2 {
            Value::Bytes(value)
        } else {
            Value::Fixed
        };
        fields.push((key >> 3, value));
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};

    fn read_packet(stream: &mut TcpStream) -> Option<Vec<u8>> {
        let mut length = [0; 4];
        stream.read_exact(&mut length).ok()?;
        let mut payload = vec![0; u32::from_le_bytes(length) as usize - 4];
        stream.read_exact(&mut payload).ok()?;
        Some(payload)
    }

    fn write_packet(stream: &mut TcpStream, payload: &[u8]) {
        let length = (payload.len() as u32 + 4).to_le_bytes();
        stream.write_all(&[&length, payload].concat()).unwrap();
    }

    /// Answers the handshake, then each command with the given code and message.
    fn fake_camera(replies: Vec<(u16, Vec<u8>)>) -> (SocketAddr, JoinHandle<Vec<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert_eq!(read_packet(&mut stream).unwrap(), SYNC);
            write_packet(&mut stream, SYNC);
            let mut commands = Vec::new();
            for (code, message) in replies {
                let command = read_packet(&mut stream).unwrap();
                // A keep-alive and a capture notification arrive first.
                write_packet(&mut stream, &[5, 0, 0]);
                write_packet(
                    &mut stream,
                    &[4, 0, 0, 0x10, 0x20, 2, 0xff, 0x8a, 0x43, 0xf4, 0, 0],
                );
                let mut reply = COMMAND.to_vec();
                reply.extend(code.to_le_bytes());
                reply.extend(&command[5..9]);
                reply.extend([0x80, 0x3f, 0]);
                reply.extend(message);
                write_packet(&mut stream, &reply);
                commands.push(command);
            }
            commands
        });
        (address, server)
    }

    /// Sends a reply recorded from a ONE X at 2026-12-24 13:15:44 UTC, in two parts.
    fn one_x_web_interface() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"]}}") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            for part in [
                r#"HTTP/1.1 200 OK

{"name":"camera.getOptions","state":"done","results":{"options":{"dateTimeZone":"2026:12:24"#,
                r#" 13:15:44+08:00"}}}"#,
            ] {
                stream.write_all(part.as_bytes()).unwrap();
                thread::sleep(Duration::from_millis(20));
            }
        });
        address
    }

    #[test]
    fn sets_and_reads_the_clock() {
        let unix_time = 1_798_117_384;
        for utc_offset in [19_800, -12_600] {
            let mut options = Vec::new();
            push_bytes_field(&mut options, 30, b"v1.18.27_build1");
            push_varint_field(&mut options, LOCAL_TIME, unix_time as u64);
            push_varint_field(&mut options, TIME_ZONE, utc_offset as i64 as u64);
            let mut reply = option_types();
            push_bytes_field(&mut reply, 2, &options);

            let (address, server) = fake_camera(vec![(OK, option_types()), (OK, reply)]);
            let mut camera = Camera::connect(address).unwrap();
            camera.set_clock(unix_time, utc_offset).unwrap();
            let clock = Clock {
                unix_time,
                utc_offset: Some(utc_offset),
            };
            assert_eq!(camera.clock().unwrap(), Some(clock));
            drop(camera);

            let commands = server.join().unwrap();
            if utc_offset > 0 {
                assert_eq!(
                    commands[0],
                    b"\x04\x00\x00\x07\x00\x02\x01\x00\x00\x80\x00\x00\
                      \x0a\x02\x0c\x0d\x12\x0a\x60\x88\xb0\xb4\xd9\x06\x68\xd8\x9a\x01"
                );
            }
            assert_eq!(
                commands[1],
                b"\x04\x00\x00\x08\x00\x02\x02\x00\x00\x80\x00\x00\x0a\x02\x0c\x0d"
            );
        }
    }

    #[test]
    fn reports_errors_and_reads_the_one_x_clock() {
        let (address, server) = fake_camera(vec![
            (ERROR, b"\x12\x0fcamera is busy.".to_vec()),
            (OK, option_types()),
            (OK, vec![0x12, 0x7f]),
        ]);
        let mut camera = Camera::connect(address).unwrap();
        camera.web_address = one_x_web_interface();
        let error = camera.set_clock(1, 0).unwrap_err().to_string();
        assert!(error.contains("camera is busy."), "{error}");
        let clock = Clock {
            unix_time: 1_798_118_144,
            utc_offset: None,
        };
        assert_eq!(camera.clock().unwrap(), Some(clock));
        let error = camera.clock().unwrap_err().to_string();
        assert!(error.contains("truncated"), "{error}");
        server.join().unwrap();
    }
}
