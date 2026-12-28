//! Framed nREPL dictionaries. Bound allocation and recursion per message.
use serde_json::{Map, Value};
use std::io::{self, Read, Write};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "malformed nREPL frame")
}

fn byte(input: &mut impl Read) -> io::Result<u8> {
    let mut b = [0];
    input.read_exact(&mut b)?;
    Ok(b[0])
}

fn number(input: &mut impl Read, first: u8, end: u8) -> io::Result<i64> {
    let mut digits = vec![first];
    loop {
        let b = byte(input)?;
        if b == end {
            break;
        }
        if !b.is_ascii_digit() || digits.len() >= 20 {
            return Err(invalid());
        }
        digits.push(b);
    }
    let n = std::str::from_utf8(&digits)
        .map_err(|_| invalid())?
        .parse::<i64>()
        .map_err(|_| invalid())?;
    if n.to_string().as_bytes() != digits {
        return Err(invalid());
    }
    Ok(n)
}

fn decode(input: &mut impl Read, tag: u8, depth: u8, remaining: &mut usize) -> io::Result<Value> {
    if depth >= 32 || *remaining == 0 {
        return Err(invalid());
    }
    *remaining -= 1;
    match tag {
        b'd' => {
            let mut map = Map::new();
            loop {
                let b = byte(input)?;
                if b == b'e' {
                    break;
                }
                if !b.is_ascii_digit() {
                    return Err(invalid());
                }
                let Value::String(key) = decode(input, b, depth + 1, remaining)? else {
                    return Err(invalid());
                };
                let tag = byte(input)?;
                if map
                    .insert(key, decode(input, tag, depth + 1, remaining)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            Ok(Value::Object(map))
        }
        b'l' => {
            let mut list = vec![];
            loop {
                let b = byte(input)?;
                if b == b'e' {
                    break;
                }
                list.push(decode(input, b, depth + 1, remaining)?);
            }
            Ok(Value::Array(list))
        }
        b'i' => {
            let b = byte(input)?;
            Ok(number(input, b, b'e')?.into())
        }
        b'0'..=b'9' => {
            let n = usize::try_from(number(input, tag, b':')?).map_err(|_| invalid())?;
            if n > 4 * 1024 * 1024 {
                return Err(invalid());
            }
            let mut buf = vec![0; n];
            input.read_exact(&mut buf)?;
            Ok(Value::String(
                String::from_utf8(buf).map_err(|_| invalid())?,
            ))
        }
        _ => Err(invalid()),
    }
}

pub fn read(input: &mut impl Read) -> io::Result<Value> {
    if byte(input)? != b'd' {
        return Err(invalid());
    }
    decode(&mut input.take(4 * 1024 * 1024), b'd', 0, &mut 65536)
}

pub fn write(w: &mut impl Write, value: &Value) -> io::Result<()> {
    match value {
        Value::Object(map) => {
            w.write_all(b"d")?;
            for (key, value) in map.iter().collect::<std::collections::BTreeMap<_, _>>() {
                write!(w, "{}:{key}", key.len())?;
                write(w, value)?;
            }
            w.write_all(b"e")
        }
        Value::Array(items) => {
            w.write_all(b"l")?;
            for value in items {
                write(w, value)?;
            }
            w.write_all(b"e")
        }
        Value::String(s) => write!(w, "{}:{s}", s.len()),
        Value::Number(n) if n.is_i64() || n.is_u64() => write!(w, "i{n}e"),
        _ => Err(invalid()),
    }
}

#[test]
fn preserves_utf8_boundaries_multiple_messages_and_rejects_malformed_frames() {
    let data = "d2:id2:λ2:op4:evaled2:xsli-2eee";
    let mut bytes = data.as_bytes();
    let mut out = vec![];
    for _ in 0..2 {
        write(&mut out, &read(&mut bytes).unwrap()).unwrap();
    }
    assert_eq!(out, data.as_bytes());
    for bad in [
        "d1:a1:x1:a1:ye",
        "d1:x9999999:",
        "d1:xi01ee",
        "d1:x2:a",
        "d1:xl",
    ] {
        assert!(read(&mut bad.as_bytes()).is_err());
    }
}
