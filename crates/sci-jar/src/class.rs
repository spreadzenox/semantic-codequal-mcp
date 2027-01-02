//! A class file, as far as its declarations go: names, types and flags. The
//! code of the methods is stepped over.
use std::collections::HashMap;

pub const PUBLIC: u16 = 1;
pub const PRIVATE: u16 = 2;
pub const PROTECTED: u16 = 4;
pub const STATIC: u16 = 8;
pub const FINAL: u16 = 0x10;
pub const VARARGS: u16 = 0x80;
pub const INTERFACE: u16 = 0x200;
pub const ABSTRACT: u16 = 0x400;
pub const SYNTHETIC: u16 = 0x1000;
pub const ANNOTATION: u16 = 0x2000;
pub const ENUM: u16 = 0x4000;

#[derive(Debug, Default)]
pub struct Member {
    pub flags: u16,
    pub name: String,
    pub descriptor: String,
    /// With type parameters and arguments, when it has any.
    pub signature: Option<String>,
}

/// What the Kotlin compiler wrote of the source.
#[derive(Debug, Default)]
pub struct Meta {
    pub kind: i32,
    pub d1: Vec<String>,
    pub d2: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Class {
    pub flags: u16,
    /// `a/b/C$D`
    pub name: String,
    pub above: String,
    pub interfaces: Vec<String>,
    pub signature: Option<String>,
    pub fields: Vec<Member>,
    pub methods: Vec<Member>,
    /// Of each class inside another that it names: the one around, its own
    /// name, its flags. Both are empty for those without a name.
    pub inner: HashMap<String, (String, String, u16)>,
    pub meta: Option<Meta>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let out = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }
    fn u1(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u2(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u4(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// UTF-8 as Java writes it: zero takes two bytes, and so does each half of a
/// letter beyond the first 65,536.
fn text(b: &[u8]) -> String {
    let (mut units, mut i) = (Vec::with_capacity(b.len()), 0);
    let at = |i: usize| u16::from(b.get(i).copied().unwrap_or(0) & 0x3f);
    while i < b.len() {
        let c = u16::from(b[i]);
        match c {
            0..=0x7f => (units.push(c), i += 1),
            0xc0..=0xdf => (units.push((c & 0x1f) << 6 | at(i + 1)), i += 2),
            _ => (units.push((c & 0xf) << 12 | at(i + 1) << 6 | at(i + 2)), i += 3),
        };
    }
    String::from_utf16_lossy(&units)
}

enum Const {
    Text(String),
    Int(i32),
    Class(u16),
    Other,
}

struct Pool(Vec<Const>);

impl Pool {
    fn text(&self, i: u16) -> Option<&str> {
        match self.0.get(usize::from(i))? {
            Const::Text(t) => Some(t),
            _ => None,
        }
    }
    fn class(&self, i: u16) -> Option<&str> {
        match self.0.get(usize::from(i))? {
            Const::Class(name) => self.text(*name),
            _ => None,
        }
    }
}

fn pool(r: &mut Reader) -> Option<Pool> {
    let count = r.u2()?;
    let mut out = vec![Const::Other];
    while out.len() < count.into() {
        let tag = r.u1()?;
        let one = match tag {
            1 => {
                let n = r.u2()?;
                Const::Text(text(r.take(n.into())?))
            }
            3 => Const::Int(r.u4()? as i32),
            7 => Const::Class(r.u2()?),
            8 | 16 | 19 | 20 => (r.take(2)?, Const::Other).1,
            15 => (r.take(3)?, Const::Other).1,
            4 | 9 | 10 | 11 | 12 | 17 | 18 => (r.take(4)?, Const::Other).1,
            // Those of eight bytes take two places.
            5 | 6 => {
                r.take(8)?;
                out.push(Const::Other);
                Const::Other
            }
            _ => return None,
        };
        out.push(one);
    }
    Some(Pool(out))
}

/// One value of an annotation; the texts it holds go to `into`.
fn value(r: &mut Reader, pool: &Pool, into: &mut Vec<String>, number: &mut i32, depth: u32) -> Option<()> {
    match r.u1()? {
        b's' => into.push(pool.text(r.u2()?)?.to_owned()),
        b'I' => {
            if let Some(Const::Int(n)) = pool.0.get(usize::from(r.u2()?)) {
                *number = *n;
            }
        }
        b'e' => _ = r.take(4)?,
        b'@' if depth < 16 => _ = annotation(r, pool, depth + 1)?,
        b'[' if depth < 16 => {
            for _ in 0..r.u2()? {
                value(r, pool, into, number, depth + 1)?;
            }
        }
        _ => _ = r.take(2)?,
    }
    Some(())
}

fn annotation(r: &mut Reader, pool: &Pool, depth: u32) -> Option<Option<Meta>> {
    let kotlin = pool.text(r.u2()?)? == "Lkotlin/Metadata;";
    let mut meta = Meta { kind: 1, ..Meta::default() };
    for _ in 0..r.u2()? {
        let name = pool.text(r.u2()?)?;
        let (mut texts, mut number) = (Vec::new(), 0);
        value(r, pool, &mut texts, &mut number, depth)?;
        match name {
            "k" => meta.kind = number,
            "d1" => meta.d1 = texts,
            "d2" => meta.d2 = texts,
            _ => {}
        }
    }
    Some(kotlin.then_some(meta))
}

fn members(r: &mut Reader, pool: &Pool) -> Option<Vec<Member>> {
    (0..r.u2()?)
        .map(|_| {
            let (flags, name, descriptor) = (r.u2()?, r.u2()?, r.u2()?);
            let mut signature = None;
            for _ in 0..r.u2()? {
                let (name, size) = (pool.text(r.u2()?)?, r.u4()?);
                let body = r.take(size as usize)?;
                if name == "Signature" {
                    signature = pool.text(u16::from_be_bytes(body.try_into().ok()?)).map(str::to_owned);
                }
            }
            Some(Member { flags, name: pool.text(name)?.into(), descriptor: pool.text(descriptor)?.into(), signature })
        })
        .collect()
}

impl Class {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let r = &mut Reader { b: bytes, at: 0 };
        if r.u4()? != 0xcafe_babe {
            return None;
        }
        r.take(4)?;
        let pool = pool(r)?;
        let mut out = Self { flags: r.u2()?, name: pool.class(r.u2()?)?.into(), ..Self::default() };
        out.above = pool.class(r.u2()?).unwrap_or("").into();
        for _ in 0..r.u2()? {
            out.interfaces.push(pool.class(r.u2()?)?.into());
        }
        out.fields = members(r, &pool)?;
        out.methods = members(r, &pool)?;
        for _ in 0..r.u2()? {
            let (name, size) = (pool.text(r.u2()?)?, r.u4()?);
            let b = &mut Reader { b: r.take(size as usize)?, at: 0 };
            match name {
                "Signature" => out.signature = pool.text(b.u2()?).map(str::to_owned),
                "InnerClasses" => {
                    for _ in 0..b.u2()? {
                        let (inner, outer, name, flags) = (b.u2()?, b.u2()?, b.u2()?, b.u2()?);
                        let of = |t: Option<&str>| t.unwrap_or("").to_owned();
                        out.inner.insert(pool.class(inner)?.to_owned(), (of(pool.class(outer)), of(pool.text(name)), flags));
                    }
                }
                "RuntimeVisibleAnnotations" => {
                    for _ in 0..b.u2()? {
                        if let Some(meta) = annotation(b, &pool, 0)? {
                            out.meta = Some(meta);
                        }
                    }
                }
                _ => {}
            }
        }
        Some(out)
    }

    /// `a/b/C$D` as `a.b.C.D`: a name may hold a `$` of its own.
    pub fn dotted(&self, name: &str) -> String {
        match self.inner.get(name) {
            Some((outer, own, _)) if !outer.is_empty() && outer != name => format!("{}.{own}", self.dotted(outer)),
            _ => name.replace('/', "."),
        }
    }
}
