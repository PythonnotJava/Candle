//! Optional browser implementations colocated with a package's FFI declaration.
//! A companion *.web.js file declares the exact symbol prefix it implements.
//! Only reachable declarations in that same Candle file can become imports.
use candle_ast::Declaration;
use candle_cir::{CirType, Function};
use candle_modules::ModuleGraph;
use std::{collections::BTreeMap, fmt::Write, fs, path::PathBuf};

pub(crate) type Packages = BTreeMap<String, (PathBuf, String)>;

pub(crate) fn discover(graph: &ModuleGraph, out: &mut Packages) -> Result<(), String> {
    for m in &graph.modules {
        if !m
            .unit
            .declarations
            .iter()
            .any(|d| matches!(d,Declaration::Function(f) if f.is_external))
        {
            continue;
        }
        let path = m.path.with_extension("web.js");
        if !path.is_file() {
            continue;
        }
        let src = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let prefix = src
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("// candle-web: "))
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .ok_or_else(|| format!("{} needs a candle-web prefix", path.display()))?;
        for d in &m.unit.declarations {
            if let Declaration::Function(f) = d {
                if f.is_external && f.name.text.starts_with(prefix) {
                    out.insert(f.name.text.clone(), (path.clone(), prefix.to_owned()));
                }
            }
        }
    }
    Ok(())
}

/// Insert optional JS fragments only for reachable external symbols.
/// Keep paths to simple JS filenames next to the declaring companion.
fn specialize(source: &str, path: &std::path::Path, names: &[&str]) -> Result<String, String> {
    let mut out = String::new();
    for line in source.lines() {
        if let Some(part) = line.trim().strip_prefix("// candle-web-part: ") {
            let mut words = part.split_whitespace();
            let file = words.next().unwrap_or_default();
            if !file.ends_with(".js")
                || !file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err(format!("invalid browser fragment in {}", path.display()));
            }
            if words.any(|prefix| names.iter().any(|name| name.starts_with(prefix))) {
                let file = path.with_file_name(file);
                out.push_str(
                    &fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?,
                );
            }
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    Ok(out)
}

pub(super) fn script(packages: &Packages, host: &[&Function]) -> Result<String, String> {
    let mut grouped = BTreeMap::<&PathBuf, Vec<&Function>>::new();
    for f in host {
        grouped.entry(&packages[&f.name].0).or_default().push(f);
    }
    let mut code = String::from(
        r#""use strict";
window.candlePackageFactory = function(Module) {
 const imports = Object.create(null);
 const instance = () => Module.cwInstance();
 const decoder = new TextDecoder("utf-8",{ignoreBOM:true}), encoder = new TextEncoder();
 function read(ref) {
   if(!ref) return "";
   const w=instance(), addr=w.candle_string_bytes(ref), n=Number(w.candle_string_length(ref));
   const heap=Module.cwHeap();
   return decoder.decode(heap.buffer instanceof ArrayBuffer ? heap.subarray(addr,addr+n) : heap.slice(addr,addr+n));
 }
 function write(str) {
   const w=instance(), bytes=encoder.encode(str ?? ""), addr=w.candle_string_alloc(bytes.length);
   if(!addr) throw new RangeError("Package string allocation failed");
   Module.cwHeap().set(bytes,addr);
   const ref=w.candle_string_adopt(addr,bytes.length);
   w.candle_string_drop(ref);
   return ref;
 }
"#,
    );
    for (path, functions) in grouped {
        let src = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let names: Vec<_> = functions.iter().map(|f| f.name.as_str()).collect();
        let src = specialize(&src, path, &names)?;
        writeln!(code, "{{\nconst host=(\n{src}\n)(Module,instance);").unwrap();
        for f in functions {
            let prefix = &packages[&f.name].1;
            let key = &f.name[prefix.len()..];
            if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err(format!("invalid package import {}", f.name));
            }
            let names = (0..f.parameters.len())
                .map(|n| format!("p{n}"))
                .collect::<Vec<_>>();
            let args = f
                .parameters
                .iter()
                .zip(&names)
                .map(|(p, name)| match p.ty {
                    CirType::String => format!("read({name})"),
                    CirType::Int => format!("Number({name})"),
                    _ => name.clone(),
                })
                .collect::<Vec<_>>()
                .join(",");
            let expr = format!("host.{key}({args})");
            let ret = match f.return_type {
                CirType::Int => format!("BigInt(Math.trunc({expr}))"),
                CirType::String => format!("write({expr})"),
                _ => expr,
            };
            writeln!(code, "imports.{}=({})=>{};", f.name, names.join(","), ret).unwrap();
        }
        code.push_str("}\n");
    }
    code.push_str("return imports;\n};\n");
    Ok(code)
}

pub(super) fn attach(mut src: String, host: &[&Function]) -> Result<String, String> {
    if host.is_empty() {
        return Ok(src);
    }
    let pos = src
        .find("wasmImports = {")
        .ok_or("missing browser import table")?
        + "wasmImports = {".len();
    let mut aliases = String::new();
    for f in host {
        // Pthreads also instantiate this module. Only the page owns the UI.
        writeln!(aliases,"\n  {}:Module.candleHost?.{} ?? (()=>{{throw Error('UI binding requires page thread')}}),",f.name,f.name).unwrap();
    }
    src.insert_str(pos, &aliases);
    Ok(src)
}
