// candle-web: ccw_
function(Module) {
    "use strict";
    const api = globalThis.crypto;
    const pending = new Map(), complete = new Map();
    let sequence = 0, offset = 0;
    // The probe verifies the payload offset for both single-thread and shared
    // wasm32 builds. Borrow the heap only inside one synchronous operation.
    function view(storage, start, count) {
        const heap = Module.cwHeap(), ptr = storage >>> 0;
        if (!offset || !ptr || ptr + offset > heap.length || start < 0 || count < 0) return null;
        const header = new DataView(heap.buffer, ptr, 8);
        const capacity = header.getUint32(0, true);
        if (header.getUint32(4, true) || capacity > 536870912 ||
            start + count > capacity || ptr + offset + capacity > heap.length) return null;
        return heap.subarray(ptr + offset + start, ptr + offset + start + count);
    }
    function snapshot(...args) {
        const src = view(...args);
        if (!src) throw Error("Invalid Web byte view");
        return new Uint8Array(src);
    }
    function requireInput(ok, reason) {
        if (!ok) throw new TypeError(reason);
    }
    async function execute(op, data, key, param, extra, length, rounds) {
        const subtle = api?.subtle;
        requireInput(subtle, "Web Crypto requires a secure context");
        switch (op) {
            case "sha256": case "sha384": case "sha512":
                return subtle.digest("SHA-" + op.slice(3), data);
            case "hmac256": case "hmac512": case "check256": case "check512": {
                const verify = op.startsWith("check");
                const hash = "SHA-" + op.slice(-3);
                // An empty HMAC key has the same padded block as a single zero.
                const k = await subtle.importKey("raw", key.length ? key : new Uint8Array(1),
                    {name:"HMAC", hash}, false, [verify ? "verify" : "sign"]);
                if (verify) return Uint8Array.of(await subtle.verify("HMAC", k, param, data));
                return subtle.sign("HMAC", k, data);
            }
            case "pbkdf2": case "hkdf": {
                requireInput(length >= 1 && length <= 8160, "Invalid derived key length");
                const name = op.toUpperCase();
                const settings = {name, hash:"SHA-256", salt:param};
                if (op === "pbkdf2") {
                    requireInput(rounds >= 1 && rounds <= 10000000 &&
                        rounds * Math.ceil(length / 32) <= 20000000, "Invalid PBKDF2 work factor");
                    settings.iterations = rounds;
                } else settings.info = extra;
                const k = await subtle.importKey("raw", data, name, false, ["deriveBits"]);
                return subtle.deriveBits(settings, k, length * 8);
            }
            case "aes-enc": case "aes-dec": {
                requireInput(key.length === 16 || key.length === 32, "Invalid AEAD key length");
                requireInput(param.length === 12, "Nonce must have 12 bytes");
                const use = op === "aes-enc" ? "encrypt" : "decrypt";
                const k = await subtle.importKey("raw", key, "AES-GCM", false, [use]);
                return subtle[use]({name:"AES-GCM", iv:param, additionalData:extra, tagLength:128}, k, data);
            }
            case "ed-public": case "ed-sign": {
                requireInput(key.length === 32, "Invalid Ed25519 seed");
                // RFC 8410 PrivateKeyInfo framing for a 32-byte Ed25519 seed.
                const der = new Uint8Array(48);
                der.set([48,46,2,1,0,48,5,6,3,43,101,112,4,34,4,32]);
                der.set(key, 16);
                let k;
                try { k = await subtle.importKey("pkcs8", der, "Ed25519", op === "ed-public", ["sign"]); }
                finally { der.fill(0); }
                if (op === "ed-sign") return subtle.sign("Ed25519", k, data);
                const {x} = await subtle.exportKey("jwk", k);
                return Uint8Array.from(atob(x.replace(/-/g, "+").replace(/_/g, "/")), ch => ch.charCodeAt(0));
            }
            case "ed-verify": {
                if (key.length !== 32 || param.length !== 64) return Uint8Array.of(0);
                const k = await subtle.importKey("raw", key, "Ed25519", false, ["verify"]);
                return Uint8Array.of(await subtle.verify("Ed25519", k, param, data));
            }
            case "rsa-sign": case "rsa-verify": {
                const verify = op === "rsa-verify";
                const k = await subtle.importKey(verify ? "spki" : "pkcs8", key,
                    {name:"RSA-PSS", hash:"SHA-256"}, false, [verify ? "verify" : "sign"]);
                requireInput(k.algorithm.modulusLength >= 2048 && k.algorithm.modulusLength <= 8192,
                    "Invalid RSA key size");
                const settings = {name:"RSA-PSS", saltLength:32};
                if (verify) return Uint8Array.of(await subtle.verify(settings, k, param, data));
                return subtle.sign(settings, k, data);
            }
            default: throw new TypeError("Algorithm unavailable on Web: " + op);
        }
    }
    // No private data is passed to the text bridge. Drop every ticket after one use.
    Candle.register("candle.crypto.result", async id => {
        const task = pending.get(id);
        if (!task) return "!Unknown Web Crypto operation";
        pending.delete(id);
        const bytes = await task;
        if (typeof bytes === "string") return bytes;
        if (bytes.byteLength > 536870912) { bytes.fill(0); return "!Result too large"; }
        complete.set(id, bytes);
        return String(bytes.byteLength);
    });
    return {
        ready() { return offset !== 0; },
        layout(storage) {
            const heap = Module.cwHeap(), ptr = storage >>> 0;
            if (!ptr || ptr + 128 > heap.length ||
                new DataView(heap.buffer, ptr, 8).getUint32(0,true) !== 128) return false;
            for (let candidate = 12; candidate <= 96; candidate += 4) {
                let i = 0;
                while (i < 24 && heap[ptr + candidate + i] === 29 + i * 7) ++i;
                if (i === 24) { offset = candidate; return true; }
            }
            return false;
        },
        random(storage, size) {
            const dest = view(storage, 0, size);
            if (!dest || !api?.getRandomValues || size > 16777216) return false;
            try {
                for (let pos = 0; pos < size; pos += 65536) {
                    const block = api.getRandomValues(new Uint8Array(Math.min(65536, size - pos)));
                    dest.set(block, pos);
                    block.fill(0);
                }
                return true;
            } catch (_) { dest.fill(0); return false; }
        },
        start(op, d, ds, dl, k, ks, kl, p, ps, pl, a, as, al, count, rounds) {
            try {
                const data = snapshot(d,ds,dl), key = snapshot(k,ks,kl);
                const param = snapshot(p,ps,pl), extra = snapshot(a,as,al);
                const id = String(++sequence);
                pending.set(id, execute(op,data,key,param,extra,count,rounds)
                    .then(bytes => new Uint8Array(bytes), err => {
                        if (err instanceof TypeError) return "!" + err.message;
                        if (op === "aes-dec") return "!Authentication failed";
                        return "!Web Crypto operation failed: " + op;
                    }).finally(() => { key.fill(0); data.fill(0); param.fill(0); extra.fill(0); }));
                return id;
            } catch (_) { return ""; }
        },
        take(id, storage, size) {
            const bytes = complete.get(id);
            if (!bytes) return false;
            complete.delete(id);
            try {
                const dest = view(storage, 0, size);
                if (!dest || bytes.length !== size) return false;
                dest.set(bytes);
                return true;
            } finally { bytes.fill(0); }
        }
    };
}
