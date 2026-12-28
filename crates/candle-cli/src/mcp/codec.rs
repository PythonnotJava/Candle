//! Paired JSON Schema + checked Candle conversion functions. A declaration
//! which cannot be encoded safely is rejected before the server starts.
use super::*;

impl Builder<'_> {
    pub(super) fn codec(&mut self, t: &TypeRef, read: bool) -> Result<(Value, String), String> {
        let kind = ty(t);
        let key = (kind.clone(), read);
        if let Some((schema, name, handles)) = self.codecs.get(&key) {
            self.handle_uses += usize::from(*handles);
            return Ok((schema.clone(), name.clone()));
        }
        let before = self.handle_uses;
        if self.active.len() >= 32 || !self.active.insert(kind.clone()) {
            return Err(format!(
                "recursive or excessively nested tool type '{kind}'"
            ));
        }
        let name = format!("__cmCodec{}", self.codecs.len() + self.active.len() - 1);
        let (schema, body) = self.body(t, read)?;
        let signature = if read {
            format!("{kind} {name}(JsonValue v)")
        } else {
            format!("String {name}({kind} v)")
        };
        writeln!(self.helpers, "{signature} {{ {body} }}").unwrap();
        self.active.remove(&kind);
        self.codecs.insert(
            key,
            (schema.clone(), name.clone(), self.handle_uses != before),
        );
        Ok((schema, name))
    }

    fn body(&mut self, t: &TypeRef, read: bool) -> Result<(Value, String), String> {
        let kind = ty(t);
        if t.nullable {
            let mut inner = t.clone();
            inner.nullable = false;
            let (schema, convert) = self.codec(&inner, read)?;
            let check = if read {
                "if (v.isNull()) { return null; }"
            } else {
                r#"if (v == null) { return "null"; }"#
            };
            let value = if read { "v" } else { "v!" };
            return Ok((
                json!({"anyOf":[schema,{"type":"null"}]}),
                format!("{check} return {convert}({value});"),
            ));
        }
        let scalar = match kind.as_str() {
            "String" => Some(("string", "v.asString()", "jsonQuote(v)")),
            "int" => Some(("integer", "v.asInt()", "formatInt(v)")),
            "double" => Some(("number", "v.asDouble()", "formatDouble(v)")),
            "bool" => Some(("boolean", "v.asBool()", r#"v ? "true" : "false""#)),
            _ => None,
        };
        if let Some((json_type, decode, encode)) = scalar {
            let expr = if read { decode } else { encode };
            return Ok((json!({"type":json_type}), format!("return {expr};")));
        }
        if t.name.text == "List" && t.arguments.len() == 1 {
            let (item, convert) = self.codec(&t.arguments[0], read)?;
            let body = if read {
                format!(
                    "{kind} out = []; for (int i=0; i<v.len(); i++) {{ out.add({convert}(v.at(i))); }} return out;"
                )
            } else {
                format!(
                    r#"List<String> out = []; for (int i=0; i<v.length; i++) {{ out.add({convert}(v[i])); }}
                    return "[" + stringJoin(out, ",") + "]";"#
                )
            };
            return Ok((json!({"type":"array","items":item}), body));
        }
        if self.handle == Some(t.name.text.as_str()) && t.arguments.len() == 1 {
            self.handle_uses += 1;
            let i = self.pools.len();
            let index = *self.pools.entry(kind.clone()).or_insert_with(|| {
                writeln!(
                    self.helpers,
                    r#"
                    class __cmPool{i} {{ static List<{kind} > items = []; }}
                    void __cmSweep{i}() {{
                        List<{kind} > pool = __cmPool{i}.items;
                        for (int j=pool.length - 1; j>=0; j--) {{
                            {kind} h = pool[j];
                            if (h.expired()) {{ pool.remove(h); }}
                        }}
                    }}"#
                )
                .unwrap();
                writeln!(self.cleanup, "__cmSweep{i}();").unwrap();
                i
            });
            let mut body = format!("List<{kind} > pool = __cmPool{index}.items;");
            if read {
                write!(
                    body,
                    r#"
                    String key = v.asString();
                    for (int i=0; i<pool.length; i++) {{
                        {kind} h = pool[i];
                        if (h.id == key) {{ h.touch(); return h; }}
                    }}
                    throw MathRangeError("Unknown, expired or closed handle. Create a new one.");"#
                )
                .unwrap();
            } else {
                body.push_str(r#"
                    v.touch();
                    if (!pool.contains(v)) {
                        if (pool.length >= 4096) { throw MathRangeError("Handle capacity reached"); }
                        pool.add(v);
                    }
                    return jsonQuote(v.id);"#);
            }
            return Ok((json!({"type":"string","minLength":1}), body));
        }
        let Some(&class) = self
            .classes
            .get(t.name.text.as_str())
            .filter(|_| t.arguments.is_empty())
        else {
            return Err(format!("unsupported tool type '{kind}'"));
        };
        let fields: Vec<_> = class
            .fields
            .iter()
            .filter(|f| !f.is_static && !f.is_getter && f.visibility == Visibility::Public)
            .collect();
        if fields.is_empty() || class.superclass.is_some() {
            return Err(format!(
                "'{kind}' needs a plain record with public fields or a Handle<T>"
            ));
        }
        let mut schema =
            json!({"type":"object","required":[],"properties":{},"additionalProperties":false});
        let mut parts = Vec::new();
        for field in &fields {
            let key = &field.name.text;
            let (mut prop, convert) = self.codec(&field.ty, read)?;
            if let Some(doc) = self.docs.get(&field.name.span) {
                prop["description"] = json!(doc);
            }
            schema["properties"][key] = prop;
            schema["required"].as_array_mut().unwrap().push(json!(key));
            if read {
                parts.push(format!("{convert}(v.get(\"{key}\"))"));
            } else {
                parts.push(format!(r#""\"{key}\":" + {convert}(v.{key})"#));
            }
        }
        let body = if read {
            let [ctor] = class.constructors.as_slice() else {
                return Err(format!(
                    "'{kind}' needs one field constructor for tool input"
                ));
            };
            if ctor.visibility!=Visibility::Public || ctor.name.is_some() || ctor.parameters.len()!=fields.len()
                || !ctor.parameters.iter().zip(fields).all(|(p,f)|matches!(p,ConstructorParameter::Field{name,..} if name.text==f.name.text)) {
                return Err(format!("'{kind}' input needs a public field constructor in declaration order"));
            }
            format!("return {kind}({});", parts.join(", "))
        } else {
            format!(r#"return "{{" + {} + "}}";"#, parts.join(" + \",\" + "))
        };
        Ok((schema, body))
    }
}
