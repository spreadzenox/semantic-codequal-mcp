//! Protocol buffers, as far as reading fields goes.

#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// A message: its fields in order.
#[derive(Clone, Copy, Debug, Default)]
pub struct Message<'a>(pub &'a [u8]);

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut out = 0u64;
    for shift in (0..64).step_by(7) {
        let (first, rest) = b.split_first()?;
        *b = rest;
        out |= u64::from(first & 0x7f) << shift;
        if first & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

fn cut<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = (b.get(..n)?, b.get(n..)?);
    *b = rest;
    Some(head)
}

impl<'a> Iterator for Message<'a> {
    type Item = (u32, Value<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let key = varint(&mut self.0)?;
        let value = match key & 7 {
            0 => Value::Number(varint(&mut self.0)?),
            1 => Value::Bytes(cut(&mut self.0, 8)?),
            2 => {
                let n = varint(&mut self.0)?;
                Value::Bytes(cut(&mut self.0, usize::try_from(n).ok()?)?)
            }
            5 => Value::Bytes(cut(&mut self.0, 4)?),
            _ => return None,
        };
        Some(((key >> 3) as u32, value))
    }
}

impl<'a> Message<'a> {
    /// The first message of `all`, that its length comes before, and what follows it.
    pub fn first(mut all: &'a [u8]) -> Option<(Self, Self)> {
        let n = varint(&mut all)?;
        let head = cut(&mut all, usize::try_from(n).ok()?)?;
        Some((Self(head), Self(all)))
    }

    pub fn number(self, field: u32) -> Option<u64> {
        self.filter_map(|(f, v)| match v {
            Value::Number(n) if f == field => Some(n),
            _ => None,
        })
        .last()
    }

    pub fn numbers(self, field: u32) -> Vec<u64> {
        let mut out = Vec::new();
        for (_, v) in self.filter(|(f, _)| *f == field) {
            match v {
                Value::Number(n) => out.push(n),
                Value::Bytes(mut b) => out.extend(std::iter::from_fn(|| varint(&mut b))),
            }
        }
        out
    }

    pub fn all(self, field: u32) -> impl Iterator<Item = Message<'a>> {
        self.filter_map(move |(f, v)| match v {
            Value::Bytes(b) if f == field => Some(Message(b)),
            _ => None,
        })
    }

    pub fn one(self, field: u32) -> Option<Message<'a>> {
        self.all(field).last()
    }

    pub fn text(self) -> String {
        String::from_utf8_lossy(self.0).into_owned()
    }
}
