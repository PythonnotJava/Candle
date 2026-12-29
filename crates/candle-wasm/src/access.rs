use super::*;

fn describe(ty: ExternType, details: bool) -> String {
    match ty {
        ExternType::Func(f) if details => {
            let names = |types: Vec<ValType>| {
                types
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            format!(
                "({}) -> ({})",
                names(f.params().collect()),
                names(f.results().collect())
            )
        }
        ExternType::Func(_) => "function".into(),
        ExternType::Global(g) if details => g.content().to_string(),
        ExternType::Global(_) => "global".into(),
        ExternType::Table(_) => "table".into(),
        ExternType::Memory(_) => "memory".into(),
        _ => "unknown".into(),
    }
}
/// Read individual metadata fields so arbitrary export names need no delimiter encoding.
pub fn cw_info(r: &Resource, imports: bool, index: i64, field: i64) -> Resource {
    Resource::make(|| {
        let module = r.module()?;
        if field == 0 {
            return Ok(number(if imports {
                module.imports().len()
            } else {
                module.exports().len()
            } as i64));
        }
        let (ns, name, ty) = if imports {
            let it = module
                .imports()
                .nth(index as usize)
                .context("import index out of range")?;
            (it.module().to_owned(), it.name().to_owned(), it.ty())
        } else {
            let it = module
                .exports()
                .nth(index as usize)
                .context("export index out of range")?;
            (String::new(), it.name().to_owned(), it.ty())
        };
        Ok(Payload::Text(match field {
            1 => ns,
            2 => name,
            3 => describe(ty, false),
            4 => describe(ty, true),
            _ => bail!("unknown metadata field"),
        }))
    })
}
fn memory(w: &mut Worker, name: &str) -> Result<Memory> {
    w.instance
        .get_memory(&mut w.store, name)
        .with_context(|| format!("missing memory export: {name}"))
}
/// Check both byte ranges at transfer time. No guest pointer escapes a memory growth.
pub fn cw_transfer(
    r: &Resource,
    name: &str,
    offset: i64,
    b: &Buffer,
    at: i64,
    len: i64,
    write: bool,
) -> Resource {
    Resource::make(|| {
        r.pool()?.with(true, |w| {
            let mem = memory(w, name)?;
            let pos = usize::try_from(offset).context("negative memory offset")?;
            ensure!(
                (0..=MAX_TRANSFER as i64).contains(&len),
                "invalid transfer length"
            );
            if write {
                b.read(at, len, |src| mem.write(&mut w.store, pos, src))
                    .context("invalid source byte range")??;
            } else {
                b.write(at, len, |dst| mem.read(&w.store, pos, dst))
                    .context("invalid destination byte range")??;
            }
            Ok(number(len))
        })
    })
}
/// Access a named memory, global or table, or instance execution metadata.
pub fn cw_access(r: &Resource, name: &str, op: i64, tag: i64, bits: i64) -> Resource {
    Resource::make(|| {
        r.pool()?.with(true, |w| match op {
            0 => Ok(number(memory(w, name)?.data_size(&w.store) as i64)),
            1 => {
                let mem = memory(w, name)?;
                ensure!(bits >= 0, "negative page count");
                Ok(number(mem.grow(&mut w.store, bits as u64)? as i64))
            }
            2 | 3 => {
                let global = w
                    .instance
                    .get_global(&mut w.store, name)
                    .with_context(|| format!("missing global: {name}"))?;
                if op == 3 {
                    let ty = global.ty(&w.store);
                    ensure!(kind(ty.content()) == tag, "global type mismatch");
                    global.set(&mut w.store, from_raw(ty.content(), bits)?)?;
                }
                Ok(Payload::Values(vec![scalar(&global.get(&mut w.store))?]))
            }
            4 => {
                let t = w
                    .instance
                    .get_table(&mut w.store, name)
                    .context("missing table export")?;
                Ok(number(t.size(&w.store) as i64))
            }
            5 => Ok(number(w.store.get_fuel()? as i64)),
            6 | 7 => {
                let data = if op == 6 {
                    &w.store.data().stdout
                } else {
                    &w.store.data().stderr
                };
                Ok(Payload::Text(String::from_utf8_lossy(data).into_owned()))
            }
            8 => Ok(number(w.store.data().exit.unwrap_or(0) as i64)),
            9 => {
                w.store.data_mut().stdout.clear();
                w.store.data_mut().stderr.clear();
                Ok(number(0))
            }
            _ => bail!("unknown instance operation"),
        })
    })
}
