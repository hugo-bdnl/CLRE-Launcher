//! Format KeyValues binaire de Steam (appcache/stats/*.bin), lu en `serde_json::Value`.

use serde_json::{json, Map, Value};

struct Reader<'a> {
    buf: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.buf.get(self.i..self.i + n)?;
        self.i += n;
        Some(s)
    }

    fn cstr(&mut self) -> Option<String> {
        let end = self.buf.get(self.i..)?.iter().position(|&b| b == 0)? + self.i;
        let s = String::from_utf8_lossy(&self.buf[self.i..end]).into_owned();
        self.i = end + 1;
        Some(s)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
    }

    fn object(&mut self, depth: u8) -> Option<Value> {
        if depth > 32 {
            return None;
        }
        let mut o = Map::new();
        while self.i < self.buf.len() {
            let t = self.buf[self.i];
            self.i += 1;
            if t == 0x08 || t == 0x0b {
                return Some(Value::Object(o));
            }
            let k = self.cstr()?;
            let v = match t {
                0x00 => self.object(depth + 1)?,
                0x01 => json!(self.cstr()?),
                0x02 => json!(self.u32()? as i32),
                0x03 => json!(f32::from_bits(self.u32()?)),
                0x04 | 0x06 => json!(self.u32()?),
                0x07 => json!(self.u64()?),
                0x0a => json!(self.u64()? as i64),
                // Chaîne UTF-16 : jamais utile ici, on la saute
                0x05 => {
                    let rest = self.buf.get(self.i..)?;
                    let end = rest.windows(2).position(|w| w == [0, 0])?;
                    self.i += end + 2;
                    Value::Null
                }
                _ => return None,
            };
            o.insert(k, v);
        }
        Some(Value::Object(o))
    }
}

pub fn parse(buf: &[u8]) -> Option<Value> {
    Reader { buf, i: 0 }.object(0)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn lit_objets_chaines_et_entiers() {
        let mut b = vec![0x00];
        b.extend(b"root\0");
        b.push(0x01);
        b.extend(b"name\0ACH_1\0");
        b.push(0x02);
        b.extend(b"data\0");
        b.extend(5i32.to_le_bytes());
        b.extend([0x08, 0x08]);
        let v = parse(&b).unwrap();
        assert_eq!(v["root"]["name"], "ACH_1");
        assert_eq!(v["root"]["data"], 5);
    }

    #[test]
    fn refuse_un_fichier_tronque() {
        assert!(parse(&[0x01, b'a']).is_none());
    }
}
