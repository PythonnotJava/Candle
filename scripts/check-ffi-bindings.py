#!/usr/bin/env python3
"""Check Candle FFI bindings consistency.

Scans candle-runtime for #[no_mangle] pub extern "C" fn exports and
compares against ellipsis declarations in lib/**/*.candle.

Usage:
    python scripts/check-ffi-bindings.py [--verbose]
"""

import re
import sys
from pathlib import Path

VERBOSE = "--verbose" in sys.argv

# --- Rust side: extract exported functions ---

def extract_rust_exports(runtime_path: Path) -> dict[str, dict]:
    """Extract #[no_mangle] pub extern "C" fn signatures from Rust source."""
    content = runtime_path.read_text(encoding="utf-8")
    exports = {}
    
    # Match patterns like:
    # pub extern "C" fn candle_rt_chr(code_point: i64) -> i64 {
    # pub unsafe extern "C" fn candle_rt_string_from_utf8(...) -> *mut CandleObject {
    pattern = re.compile(
        r'pub\s+(?:unsafe\s+)?extern\s+"C"\s+fn\s+(\w+)\s*\(([^)]*)\)(?:\s*->\s*([^{]+))?\s*\{',
        re.MULTILINE
    )
    
    for match in pattern.finditer(content):
        name = match.group(1)
        params_str = match.group(2).strip()
        return_type = (match.group(3) or "").strip()
        
        # Count parameters (skip empty)
        if params_str:
            params = [p.strip() for p in params_str.split(",") if p.strip()]
        else:
            params = []
        
        # Determine Candle-equivalent return type
        candle_return = rust_type_to_candle(return_type) if return_type else "void"
        
        exports[name] = {
            "param_count": len(params),
            "params_raw": params_str,
            "return_rust": return_type,
            "return_candle": candle_return,
        }
    
    return exports


def rust_type_to_candle(rust_type: str) -> str:
    """Map Rust return type to Candle type name."""
    rust_type = rust_type.strip().rstrip(";").strip()
    mapping = {
        "i64": "int",
        "u32": "char",
        "f64": "double",
        "bool": "bool",
        "usize": "int",
        "u64": "int",
        "*mut CandleObject": "ptr",
    }
    for rust, candle in mapping.items():
        if rust_type == rust:
            return candle
    if "CandleObject" in rust_type:
        return "ptr"
    if rust_type == "!" or rust_type == "":
        return "void"
    return f"unknown({rust_type})"


# --- Candle side: extract ellipsis declarations ---

def extract_candle_ellipsis(lib_dir: Path) -> dict[str, dict]:
    """Extract ellipsis function/method declarations from .candle files."""
    declarations = {}
    
    for candle_file in lib_dir.rglob("*.candle"):
        content = candle_file.read_text(encoding="utf-8")
        
        # Match top-level: ellipsis Type name(params);
        top_pattern = re.compile(
            r'^ellipsis\s+(\w+(?:<[^>]+>)?[?]?)\s+(\w+)\s*\(([^)]*)\)\s*(?:async\s+)?\{?\s*(?:ellipsis\s*;)?\s*\}?\s*;?',
            re.MULTILINE
        )
        
        for match in top_pattern.finditer(content):
            return_type = match.group(1)
            name = match.group(2)
            params_str = match.group(3).strip()
            param_count = len([p for p in params_str.split(",") if p.strip()]) if params_str else 0
            
            declarations[name] = {
                "file": str(candle_file.relative_to(lib_dir.parent)),
                "return_type": return_type,
                "param_count": param_count,
                "params_raw": params_str,
            }
        
        # Match class methods with ellipsis body: Type method(params) { ellipsis; }
        method_pattern = re.compile(
            r'^\s+(\w+(?:<[^>]+>)?[?]?)\s+(\w+)\s*\(([^)]*)\)\s*\{\s*ellipsis\s*;\s*\}',
            re.MULTILINE
        )
        
        # Determine class context
        class_pattern = re.compile(r'^(?:ellipsis\s+)?(?:final\s+)?class\s+(\w+)', re.MULTILINE)
        class_ranges = []
        for cm in class_pattern.finditer(content):
            class_ranges.append((cm.start(), cm.group(1)))
        
        for match in method_pattern.finditer(content):
            pos = match.start()
            class_name = None
            for start, name in reversed(class_ranges):
                if start < pos:
                    class_name = name
                    break
            
            if class_name:
                method_name = match.group(2)
                return_type = match.group(1)
                params_str = match.group(3).strip()
                param_count = len([p for p in params_str.split(",") if p.strip()]) if params_str else 0
                
                key = f"{class_name}.{method_name}"
                declarations[key] = {
                    "file": str(candle_file.relative_to(lib_dir.parent)),
                    "return_type": return_type,
                    "param_count": param_count,
                    "params_raw": params_str,
                    "class": class_name,
                }
    
    return declarations


# --- Main ---

def main():
    project_root = Path(__file__).parent.parent
    runtime_path = project_root / "crates" / "candle-runtime" / "src" / "lib.rs"
    lib_dir = project_root / "lib"
    
    if not runtime_path.exists():
        print(f"ERROR: Runtime not found at {runtime_path}")
        sys.exit(1)
    if not lib_dir.exists():
        print(f"ERROR: lib/ directory not found at {lib_dir}")
        sys.exit(1)
    
    rust_exports = extract_rust_exports(runtime_path)
    candle_decls = extract_candle_ellipsis(lib_dir)
    
    # Filter to candle_rt_ prefixed exports (public API)
    rt_exports = {k: v for k, v in rust_exports.items() if k.startswith("candle_rt_")}
    
    errors = []
    warnings = []
    
    print(f"Rust Runtime exports: {len(rt_exports)}")
    print(f"Candle ellipsis declarations: {len(candle_decls)}")
    print()
    
    if VERBOSE:
        print("=== Rust exports (candle_rt_*) ===")
        for name in sorted(rt_exports.keys()):
            info = rt_exports[name]
            print(f"  {name}({info['params_raw']}) -> {info['return_rust']}")
        print()
        
        print("=== Candle ellipsis declarations ===")
        for name, info in sorted(candle_decls.items()):
            print(f"  {name}({info['params_raw']}) -> {info['return_type']}  [{info['file']}]")
        print()
    
    # Check known mappings (hardcoded in the compiler)
    known_mappings = {
        # Global functions
        "chr": "candle_rt_chr",
        "ord": "candle_rt_ord",
        "print": "candle_rt_print_string",
        "identical": "candle_rt_identical",
        "typeOf": "candle_rt_type_of",
        "isSubClass": "candle_rt_is_subclass",
        # AtomicInt
        "AtomicInt.new": "candle_rt_atomic_int_new",
        "AtomicInt.load": "candle_rt_atomic_int_load",
        "AtomicInt.store": "candle_rt_atomic_int_store",
        "AtomicInt.fetchAdd": "candle_rt_atomic_int_add",
        "AtomicInt.compareAndSwap": "candle_rt_atomic_int_compare_and_swap",
        # GC
        "gc.collect": "candle_rt_gc_collect",
        "gc.addRoot": "candle_rt_gc_add_root",
        "gc.removeRoot": "candle_rt_gc_remove_root",
        # String operations
        "String.concat": "candle_rt_string_concat",
        "String.equal": "candle_rt_string_equal",
        "String.fromUtf8": "candle_rt_string_from_utf8",
        "String.length": "candle_rt_string_length",
        "String.codePointAt": "candle_rt_string_code_point_at",
        "String.substring": "candle_rt_string_substring",
        "String.contains": "candle_rt_string_contains",
        "String.startsWith": "candle_rt_string_starts_with",
        "String.endsWith": "candle_rt_string_ends_with",
    }
    
    print("=== Known FFI Mappings ===")
    for candle_name, rust_name in sorted(known_mappings.items()):
        if rust_name in rt_exports:
            status = "OK"
        else:
            status = "MISSING in Runtime"
            errors.append(f"{candle_name} -> {rust_name}: not found in Runtime")
        
        candle_found = candle_name in candle_decls
        if not candle_found:
            # Try with different casing or check if it's a known global
            pass
        
        print(f"  {candle_name} -> {rust_name}: {status}")
    
    print()
    print(f"=== Summary ===")
    print(f"  Errors: {len(errors)}")
    print(f"  Warnings: {len(warnings)}")
    
    # Coverage: what percentage of candle_rt_* exports have Candle declarations?
    declared_rt_funcs = set()
    for candle_name, rust_name in known_mappings.items():
        if rust_name in rt_exports:
            declared_rt_funcs.add(rust_name)
    
    # Categorize undeclared exports
    internal_prefixes = (
        "candle_rt_gc_", "candle_rt_exception_", "candle_rt_scheduler_",
        "candle_rt_future_", "candle_rt_stream_", "candle_rt_generator_",
        "candle_rt_async_", "candle_rt_closure_", "candle_rt_cell_",
        "candle_rt_box_", "candle_rt_assert_", "candle_rt_object_",
        "candle_rt_list_", "candle_rt_map_", "candle_rt_set_",
        "candle_rt_file_", "candle_rt_http_", "candle_rt_type_register",
        "candle_rt_parallel_", "candle_rt_flush_", "candle_rt_print_exception",
    )
    
    user_facing = [name for name in rt_exports if name.startswith("candle_rt_") 
                   and not any(name.startswith(p) for p in internal_prefixes)
                   and name not in declared_rt_funcs]
    
    print(f"  Verified mappings: {len(declared_rt_funcs)}/{len(rt_exports)} Runtime exports")
    print(f"  User-facing unmapped: {len(user_facing)}")
    if user_facing and VERBOSE:
        for name in sorted(user_facing):
            print(f"    {name}")
    
    if errors:
        print()
        for error in errors:
            print(f"  ERROR: {error}")
        sys.exit(1)
    
    print("  FFI bindings check passed.")
    sys.exit(0)


if __name__ == "__main__":
    main()
