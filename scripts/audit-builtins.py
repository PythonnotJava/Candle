#!/usr/bin/env python3
"""Audit Candle builtin APIs across declaration and implementation layers.

This is intentionally marker-based: builtin lowering is distributed across semantic,
interpreter, CIR, LLVM and Runtime. The manifest makes that coupling explicit and
causes CI to fail when a declared core API silently loses a backend implementation.
"""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
# Each crate was split into `src/parts/*.rs` (and `src/lower/*.rs`) long ago;
# scanning only `lib.rs` produced 34 false negatives. Glob every `.rs` file.
LAYERS = {
    "semantic": ROOT / "crates/candle-semantic/src",
    "interpreter": ROOT / "crates/candle-interpreter/src",
    "cir": ROOT / "crates/candle-cir/src",
    "llvm": ROOT / "crates/candle-codegen-llvm/src",
    "runtime": ROOT / "crates/candle-runtime/src",
}
SOURCES = {
    name: "\n".join(
        path.read_text(encoding="utf-8") for path in sorted(directory.rglob("*.rs"))
    )
    for name, directory in LAYERS.items()
}

# api: declaration file, declaration marker, required implementation markers by layer
APIS = {
    "Object.runtimeType": ("lib/core/object.candle", "runtimeType", {"semantic": "runtimeType", "interpreter": "runtimeType", "cir": "ObjectRuntimeType", "llvm": "candle_rt_type_of", "runtime": "candle_rt_type_of"}),
    "Object.hashCode": ("lib/core/object.candle", "hashCode", {"semantic": "hashCode", "interpreter": "hashCode", "cir": "ObjectHash", "llvm": "candle_rt_object_hash", "runtime": "candle_rt_object_hash"}),
    "Object.toString": ("lib/core/object.candle", "toString", {"semantic": "toString", "interpreter": "toString", "cir": "toString"}),
    "String.length": ("lib/core/string.candle", "int length", {"semantic": '"length"', "interpreter": '"length"', "cir": "StringLength", "llvm": "candle_rt_string_length", "runtime": "candle_rt_string_length"}),
    "String.index": ("lib/core/string.candle", "char __get__(int index)", {"semantic": "Type::String", "interpreter": "Value::String", "cir": "StringCodePointAt", "llvm": "candle_rt_string_code_point_at", "runtime": "candle_rt_string_code_point_at"}),
    "String.codePointAt": ("lib/core/string.candle", "codePointAt", {"semantic": "codePointAt", "interpreter": "codePointAt", "cir": "StringCodePointAt", "llvm": "candle_rt_string_code_point_at", "runtime": "candle_rt_string_code_point_at"}),
    "String.substring": ("lib/core/string.candle", "substring", {"semantic": "substring", "interpreter": "substring", "cir": "StringSubstring", "llvm": "candle_rt_string_substring", "runtime": "candle_rt_string_substring"}),
    "String.contains": ("lib/core/string.candle", "contains", {"semantic": "contains", "interpreter": "contains", "cir": "StringContains", "llvm": "candle_rt_string_contains", "runtime": "candle_rt_string_contains"}),
    "String.startsWith": ("lib/core/string.candle", "startsWith", {"semantic": "startsWith", "interpreter": "startsWith", "cir": "StringStartsWith", "llvm": "candle_rt_string_starts_with", "runtime": "candle_rt_string_starts_with"}),
    "String.endsWith": ("lib/core/string.candle", "endsWith", {"semantic": "endsWith", "interpreter": "endsWith", "cir": "StringEndsWith", "llvm": "candle_rt_string_ends_with", "runtime": "candle_rt_string_ends_with"}),
    "String.iterator": ("lib/core/string.candle", "iterator()", {"semantic": "iterator", "interpreter": "iterator", "cir": "StringIteratorNew", "llvm": "candle_rt_string_iterator_new", "runtime": "candle_rt_string_iterator_new"}),
    "List.length": ("lib/collection/list.candle", "int length", {"semantic": '"length"', "interpreter": '"length"', "cir": "ListLength", "llvm": "candle_rt_list_length", "runtime": "candle_rt_list_length"}),
    "List.index": ("lib/collection/list.candle", "T __get__(int index)", {"semantic": "List__", "interpreter": "Value::List", "cir": "ListGet", "llvm": "candle_rt_list_get", "runtime": "candle_rt_list_get"}),
    "List.add": ("lib/collection/list.candle", "void add", {"semantic": '"add"', "interpreter": 'member.text == "add"', "cir": "ListAdd", "llvm": "candle_rt_list_add", "runtime": "candle_rt_list_add"}),
    "List.remove": ("lib/collection/list.candle", "bool remove", {"semantic": '"remove"', "interpreter": 'member.text == "remove"', "cir": "ListRemove", "llvm": "candle_rt_list_remove", "runtime": "candle_rt_list_remove"}),
    "List.contains": ("lib/collection/list.candle", "bool contains", {"semantic": '"contains"', "interpreter": 'member.text == "contains"', "cir": "ListContains", "llvm": "candle_rt_list_contains", "runtime": "candle_rt_list_contains"}),
    "Set.add": ("lib/collection/set.candle", "bool add", {"semantic": '"add"', "interpreter": '"add" | "contains" | "remove"', "cir": "SetAdd", "llvm": "candle_rt_set_add", "runtime": "candle_rt_set_add"}),
    "Set.remove": ("lib/collection/set.candle", "bool remove", {"semantic": '"remove"', "interpreter": '"add" | "contains" | "remove"', "cir": "SetRemove", "llvm": "candle_rt_set_remove", "runtime": "candle_rt_set_remove"}),
    "Set.contains": ("lib/collection/set.candle", "bool contains", {"semantic": '"contains"', "interpreter": '"add" | "contains" | "remove"', "cir": "SetContains", "llvm": "candle_rt_set_contains", "runtime": "candle_rt_set_contains"}),
    "Map.index": ("lib/collection/map.candle", "V __get__(K key)", {"semantic": "Map__", "interpreter": "Value::Map", "cir": "MapGet", "llvm": "candle_rt_map_get", "runtime": "candle_rt_map_get"}),
    "Map.containsKey": ("lib/collection/map.candle", "containsKey", {"semantic": "containsKey", "interpreter": "containsKey", "cir": "MapContainsKey", "llvm": "candle_rt_map_contains_key", "runtime": "candle_rt_map_contains_key"}),
    "Map.remove": ("lib/collection/map.candle", "bool remove", {"semantic": '"remove"', "interpreter": '"containsKey" | "remove"', "cir": "MapRemove", "llvm": "candle_rt_map_remove", "runtime": "candle_rt_map_remove"}),
    "Map.keys": ("lib/collection/map.candle", "List<K> keys", {"semantic": '"keys"', "interpreter": '"keys"', "cir": "MapKeys", "llvm": "candle_rt_map_keys", "runtime": "candle_rt_map_keys"}),
    "Map.values": ("lib/collection/map.candle", "List<V> values", {"semantic": '"values"', "interpreter": '"values"', "cir": "MapValues", "llvm": "candle_rt_map_values", "runtime": "candle_rt_map_values"}),
    "Iterator.current": ("lib/collection/iterator.candle", "T current", {"semantic": '"current"', "interpreter": '"current"', "cir": "IteratorCurrent", "llvm": "iterator_current", "runtime": "iterator_current"}),
    "Iterator.moveNext": ("lib/collection/iterator.candle", "moveNext", {"semantic": "moveNext", "interpreter": "moveNext", "cir": "IteratorMoveNext", "llvm": "iterator_move_next", "runtime": "iterator_move_next"}),
    "Type.id": ("lib/core/type.candle", "int id", {"semantic": '"id"', "interpreter": '"id"', "cir": "TypeId", "llvm": "candle_rt_type_id", "runtime": "candle_rt_type_id"}),
    "Type.name": ("lib/core/type.candle", "String name", {"semantic": '"name"', "interpreter": '"name"', "cir": "TypeName", "llvm": "candle_rt_type_name", "runtime": "candle_rt_type_name"}),
    "Type.parent": ("lib/core/type.candle", "Type? parent", {"semantic": '"parent"', "interpreter": '"parent"', "cir": "TypeParent", "llvm": "candle_rt_type_parent_object", "runtime": "candle_rt_type_parent_object"}),
    "File.read": ("lib/io/file.candle", "String read()", {"semantic": '"read"', "interpreter": '"read"', "cir": "FileHandleRead", "llvm": "candle_rt_file_read", "runtime": "candle_rt_file_read"}),
    "File.readBytes": ("lib/io/file.candle", "readBytes", {"semantic": "readBytes", "interpreter": "readBytes", "cir": "FileHandleReadBytes", "llvm": "candle_rt_file_read_bytes", "runtime": "candle_rt_file_read_bytes"}),
    "File.write": ("lib/io/file.candle", "void write(String", {"semantic": '"write"', "interpreter": '"write"', "cir": "FileHandleWrite", "llvm": "candle_rt_file_write", "runtime": "candle_rt_file_write"}),
    "File.writeBytes": ("lib/io/file.candle", "writeBytes", {"semantic": "writeBytes", "interpreter": "writeBytes", "cir": "FileHandleWriteBytes", "llvm": "candle_rt_file_write_bytes", "runtime": "candle_rt_file_write_bytes"}),
    "File.seek": ("lib/io/file.candle", "int seek", {"semantic": '"seek"', "interpreter": '"seek"', "cir": "FileHandleSeek", "llvm": "candle_rt_file_seek", "runtime": "candle_rt_file_seek"}),
    "File.close": ("lib/io/file.candle", "void close", {"semantic": '"close"', "interpreter": 'name == "close"', "cir": "FileHandleClose", "llvm": "candle_rt_file_close", "runtime": "candle_rt_file_close"}),
}

rows = []
failed = False
for api, (decl_file, decl_marker, markers) in APIS.items():
    declaration = (ROOT / decl_file).read_text(encoding="utf-8")
    statuses = {"declaration": decl_marker in declaration}
    for layer, marker in markers.items():
        statuses[layer] = marker in SOURCES[layer]
    if not statuses["declaration"] or any(not statuses[layer] for layer in markers):
        failed = True
    rows.append((api, statuses))

columns = ["declaration", "semantic", "interpreter", "cir", "llvm", "runtime"]
print("| API | " + " | ".join(columns) + " |")
print("|---|" + "---|" * len(columns))
for api, statuses in rows:
    print(f"| `{api}` | " + " | ".join("yes" if statuses.get(col) is True else "NO" if statuses.get(col) is False else "n/a" for col in columns) + " |")

missing = [(api, [col for col, value in status.items() if value is False]) for api, status in rows if any(value is False for value in status.values())]
if missing:
    print("\nMissing coverage:", file=sys.stderr)
    for api, layers in missing:
        print(f"- {api}: {', '.join(layers)}", file=sys.stderr)
    sys.exit(1)
print(f"\nAll {len(rows)} audited builtin APIs have full marker coverage.")
