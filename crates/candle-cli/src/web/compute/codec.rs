//! Emit paired codecs. A value can cross the worker boundary only when its
//! complete representation is known statically, in both directions.
use super::*;

impl Builder<'_> {
    pub(super) fn codec(&mut self, t: &TypeRef) -> Result<usize, String> {
        let kind = ty(t);
        if let Some(i) = self.codecs.get(&kind) {
            return Ok(*i);
        }
        if self.active.len() >= 32 || !self.active.insert(kind.clone()) {
            return Err(format!("recursive or deeply nested value {kind}"));
        }
        let (put, get) = self.bodies(t)?;
        self.active.remove(&kind);
        let i = self.codecs.len();
        self.codecs.insert(kind.clone(), i);
        let packet = &self.packet;
        writeln!(self.source,"void __cwPut{i}({packet} p, {kind} v) {{ {put} }}\n{kind} __cwGet{i}({packet} p) {{ {get} }}").unwrap();
        Ok(i)
    }

    fn bodies(&mut self, t: &TypeRef) -> Result<(String, String), String> {
        let kind = ty(t);
        if t.nullable {
            let mut base = t.clone();
            base.nullable = false;
            let k = self.codec(&base)?;
            return Ok((
                format!("p.putBool(v != null); if (v != null) {{ __cwPut{k}(p,v!); }}"),
                format!("if (!p.readBool()) {{ return null; }} return __cwGet{k}(p);"),
            ));
        }
        match (t.name.text.as_str(), t.arguments.as_slice()) {
            ("int" | "String" | "bool" | "double", []) => {
                let mut suffix = kind.clone();
                suffix[..1].make_ascii_uppercase();
                Ok((
                    format!("p.put{suffix}(v);"),
                    format!("return p.read{suffix}();"),
                ))
            }
            ("char", []) => Ok((
                "p.putInt(ord(v));".into(),
                "return chr(p.readInt());".into(),
            )),
            ("List", [element]) => {
                let k = self.codec(element)?;
                Ok((
                    format!(
                        "p.putInt(v.length); for (int i=0; i<v.length; i++) {{ __cwPut{k}(p,v[i]); }}"
                    ),
                    format!(
                        "{kind} v = []; int n=p.readInt(); for (int i=0; i<n; i++) {{ v.add(__cwGet{k}(p)); }} return v;"
                    ),
                ))
            }
            ("Map", [key, value]) => {
                let k = self.codec(key)?;
                let j = self.codec(value)?;
                let kt = ty(key);
                Ok((
                    format!(
                        "List<{kt}> keys = v.keys; p.putInt(keys.length); for (int i=0; i<keys.length; i++) {{ {kt} key=keys[i]; __cwPut{k}(p,key); __cwPut{j}(p,v[key]); }}"
                    ),
                    format!(
                        "{kind} v = {{}}; int n=p.readInt(); for (int i=0; i<n; i++) {{ {kt} key=__cwGet{k}(p); v[key]=__cwGet{j}(p); }} return v;"
                    ),
                ))
            }
            ("Array", [element]) if ty(element) == "double" => {
                Ok(("p.putArray(v);".into(), "return p.readArray();".into()))
            }
            ("Array", _) => Err(
                "Panum worker arrays require Array<double>. Use Int64List for integer slots".into(),
            ),
            (_, []) => self.record(&kind),
            _ => Err(format!("unsupported worker value '{kind}'")),
        }
    }

    pub(super) fn direct_view(&self, kind: &str) -> bool {
        (kind.ends_with("List") || kind.ends_with("_ByteData"))
            && self
                .classes
                .get(kind)
                .is_some_and(|c| self.typed_data(c.file))
    }

    fn typed_data(&self, file: FileId) -> bool {
        self.graph.modules.iter().any(|m| {
            m.source.id() == file
                && m.path
                    .parent()
                    .is_some_and(|p| p.ends_with("lib/typed_data"))
        })
    }

    fn record(&mut self, kind: &str) -> Result<(String, String), String> {
        let Some(c) = self.classes.get(kind).cloned() else {
            return Err(format!("unsupported worker value '{kind}'"));
        };
        if self.typed_data(c.file) {
            if kind.ends_with("_ByteBuffer") {
                return Ok((
                    "p.putBytes(v.storage,0,v.lengthInBytes);".into(),
                    "return p.unpackView();".into(),
                ));
            }
            if kind.ends_with("List") || kind.ends_with("_ByteData") {
                return Ok((
                    "p.putBytes(v.buffer.storage,v.offsetInBytes,v.lengthInBytes);".into(),
                    format!("alias raw = p.unpackView(); return {kind}.view(raw);"),
                ));
            }
        }
        let Some(fields) = c.fields else {
            return Err(format!(
                "'{kind}' needs a plain value class with a public field constructor in declaration order"
            ));
        };
        let mut write = String::new();
        let mut read = Vec::new();
        for (field, t) in fields {
            let k = self.codec(&t)?;
            write!(write, "__cwPut{k}(p,v.{field}); ").unwrap();
            read.push(format!("__cwGet{k}(p)"));
        }
        Ok((write, format!("return {kind}({});", read.join(", "))))
    }
}

impl Record {
    pub(super) fn describe(c: &ClassDeclaration) -> Self {
        let fields: Vec<_> = c
            .fields
            .iter()
            .filter(|f| !f.is_static && !f.is_getter)
            .collect();
        let ctor = c
            .constructors
            .iter()
            .find(|x| x.name.is_none() && x.visibility == Visibility::Public);
        let plain = !fields.is_empty()
            && c.superclass.is_none()
            && c.type_parameters.is_empty()
            && ctor.is_some_and(|x| {
                x.body.statements.is_empty() && x.parameters.len()==fields.len()
                && x.parameters.iter().zip(&fields).all(|(p,f)|f.visibility==Visibility::Public &&
                    matches!(p,ConstructorParameter::Field{name,..} if name.text==f.name.text))
            });
        Self {
            file: c.name.span.file,
            fields: plain.then(|| {
                fields
                    .into_iter()
                    .map(|f| (f.name.text.clone(), f.ty.clone()))
                    .collect()
            }),
        }
    }
}
