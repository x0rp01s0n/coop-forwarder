use std::collections::BTreeMap;

/// Minimal Bencode codec for Mainline DHT KRPC messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BValue {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<BValue>),
    Dict(BTreeMap<Vec<u8>, BValue>),
}

impl BValue {
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            BValue::Int(i) => {
                out.push(b'i');
                out.extend_from_slice(i.to_string().as_bytes());
                out.push(b'e');
            }
            BValue::Bytes(b) => {
                out.extend_from_slice(b.len().to_string().as_bytes());
                out.push(b':');
                out.extend_from_slice(b);
            }
            BValue::List(items) => {
                out.push(b'l');
                for item in items {
                    item.encode(out);
                }
                out.push(b'e');
            }
            BValue::Dict(map) => {
                out.push(b'd');
                for (k, v) in map {
                    out.extend_from_slice(k.len().to_string().as_bytes());
                    out.push(b':');
                    out.extend_from_slice(k);
                    v.encode(out);
                }
                out.push(b'e');
            }
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode(&mut out);
        out
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            BValue::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&BTreeMap<Vec<u8>, BValue>> {
        match self {
            BValue::Dict(d) => Some(d),
            _ => None,
        }
    }

    pub fn get(&self, key: &[u8]) -> Option<&BValue> {
        self.as_dict()?.get(key)
    }
}

pub fn decode(data: &[u8]) -> Option<BValue> {
    let mut pos = 0;
    let v = decode_at(data, &mut pos, 0)?;
    Some(v)
}

fn decode_at(data: &[u8], pos: &mut usize, depth: usize) -> Option<BValue> {
    if depth > 16 || *pos >= data.len() {
        return None;
    }
    match data[*pos] {
        b'i' => {
            *pos += 1;
            let start = *pos;
            while *pos < data.len() && data[*pos] != b'e' {
                *pos += 1;
            }
            if *pos >= data.len() {
                return None;
            }
            let s = std::str::from_utf8(&data[start..*pos]).ok()?;
            *pos += 1;
            let n = s.parse::<i64>().ok()?;
            Some(BValue::Int(n))
        }
        b'l' => {
            *pos += 1;
            let mut list = Vec::new();
            while *pos < data.len() && data[*pos] != b'e' {
                list.push(decode_at(data, pos, depth + 1)?);
            }
            if *pos >= data.len() {
                return None;
            }
            *pos += 1;
            Some(BValue::List(list))
        }
        b'd' => {
            *pos += 1;
            let mut map = BTreeMap::new();
            while *pos < data.len() && data[*pos] != b'e' {
                let key = match decode_at(data, pos, depth + 1)? {
                    BValue::Bytes(b) => b,
                    _ => return None,
                };
                let val = decode_at(data, pos, depth + 1)?;
                map.insert(key, val);
            }
            if *pos >= data.len() {
                return None;
            }
            *pos += 1;
            Some(BValue::Dict(map))
        }
        b'0'..=b'9' => {
            let start = *pos;
            while *pos < data.len() && data[*pos] != b':' {
                if !data[*pos].is_ascii_digit() {
                    return None;
                }
                *pos += 1;
            }
            if *pos >= data.len() {
                return None;
            }
            let len_str = std::str::from_utf8(&data[start..*pos]).ok()?;
            let len = len_str.parse::<usize>().ok()?;
            *pos += 1;
            if data.len() - *pos < len {
                return None;
            }
            let bytes = data[*pos..*pos + len].to_vec();
            *pos += len;
            Some(BValue::Bytes(bytes))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bencode_roundtrip() {
        let mut d = BTreeMap::new();
        d.insert(b"seq".to_vec(), BValue::Int(42));
        d.insert(b"v".to_vec(), BValue::Bytes(b"hello".to_vec()));
        let enc = BValue::Dict(d.clone()).to_bytes();
        assert_eq!(enc, b"d3:seqi42e1:v5:helloe");
        assert_eq!(decode(&enc), Some(BValue::Dict(d)));
    }
}
