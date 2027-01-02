# crypto

通过 `import crypto;` 使用 `Crypto`。密钥、消息、签名和输出使用 `Uint8List`。传入子视图只处理指定区间。文本可通过 `Uint8List.fromUtf8` 和 `toUtf8()` 转换。

```candle
import crypto;
import typed_data;

Future<int> main() async {
    Uint8List key = Crypto.generateKey();
    Uint8List data = Uint8List.fromUtf8("Hello, Candle!");
    Uint8List context = Uint8List.fromUtf8("demo/v1");
    Uint8List packet = await Crypto.seal(key, data, aad: context);
    Uint8List result = await Crypto.open(key, packet, aad: context);
    key.fillRange(0, key.length, 0);
    print(result.toUtf8());
    return 0;
}
```

`seal` 每次用系统或浏览器的随机源生成 12 字节 nonce。返回值依次包含 nonce、AES-GCM 密文和 16 字节认证标签。`aad` 参与认证，解密时需提供相同字节。密钥与关联数据都不包含在返回值里。输入截断、认证失败、算法不可用等情况抛出 `CryptoError`，签名或 MAC 不匹配返回 false。

## 可用接口

| 功能 | 调用方式 | 原生与解释器 | 浏览器 |
|---|---|---|---|
| 随机数 | `randomBytes(length)`、`generateKey(bits: 256)` | 系统随机源 | `getRandomValues` |
| 摘要 | `sha256`、`sha384`、`sha512` | 支持 | 支持 |
| 其他摘要 | `sha3_256`、`sha3_512`、`blake3` | 支持 | 不支持 |
| 消息认证 | `hmacSha256(key, message)`、`verifyHmacSha256(key, message, tag)`，也提供 SHA-512 版本 | 支持 | 支持 |
| 派生密钥 | `hkdfSha256(secret, salt, info: context)`、`pbkdf2Sha256(password, salt)` | 支持 | 支持 |
| 口令派生 | `argon2id(password, salt)` | 支持 | 不支持 |
| 认证加密 | `seal`、`open`、`aesGcmEncrypt`、`aesGcmDecrypt` | 支持 | 支持 |
| ChaCha20-Poly1305 | `chacha20Poly1305Encrypt`、`chacha20Poly1305Decrypt` | 支持 | 不支持 |
| Ed25519 | `generateEd25519()`、`ed25519PublicKey(seed)`、`signEd25519(seed, message)`、`verifyEd25519(publicKey, message, signature)` | 支持 | 取决于浏览器 |
| RSA-PSS | `signRsaPss(privateDer, message)`、`verifyRsaPss(publicDer, message, signature)` | 导入已有密钥 | 导入已有密钥 |
| 本机密钥保护 | `protectKey(key)`、`unprotectKey(protectedBytes)` | 仅 Windows | 不支持 |

`randomBytes`、`generateKey` 和 `isWeb()` 同步返回。其余密码学操作统一返回 `Future`。原生计算在当前执行线程调用 Rust 提供方，耗时的口令派生宜放在工作线程。浏览器在页面主线程通过 [Web Crypto](https://developer.mozilla.org/en-US/docs/Web/API/SubtleCrypto) 异步完成计算，需要 HTTPS 或 localhost 等安全上下文。编译 `--target web` 后一并部署输出目录中的 `candle.packages.js`。这些接口未面向独立 WASI 程序实现。

## 参数与密钥

- `randomBytes` 单次最多 16 MiB。`generateKey` 支持 128 或 256 位。模拟用的 `Encode.seed` 不影响安全随机源。
- 低层 AEAD 方法按 `(key, nonce, bytes, aad: ...)` 调用，输出为密文紧跟标签。同一密钥不能重复使用 nonce。AES-GCM 接受 16 或 32 字节密钥，ChaCha20-Poly1305 接受 32 字节密钥。两者均使用 12 字节 nonce 和 16 字节标签。需要自动生成 nonce 时用 `seal`。
- 派生长度 `length` 以字节为单位，默认 32。HKDF 使用 SHA-256。PBKDF2 默认 600000 次迭代。Argon2id v1.3 默认使用 65536 KiB、3 次迭代和 1 条通道。口令派生时为每条记录单独生成随机盐，例如 `Crypto.randomBytes(16)`，保存盐、算法和所用参数。测试向量里的短盐和低迭代数仅用于校验。
- Ed25519 私钥为 32 字节种子，公钥为 32 字节原始数据。生成的 `Ed25519KeyPair` 提供 `privateKey`、`publicKey` 和 `clear()`。清理只覆盖该对象持有的种子缓冲区，既有副本不受影响。RSA-PSS 采用 SHA-256、32 字节盐，私钥使用未加密 PKCS#8 DER，公钥使用 SPKI DER。
- Windows 本机密钥保护使用 [DPAPI 当前用户范围](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata)。通常需要原用户及原计算机才能恢复。切勿把这种包装当作跨设备备份。
- Windows 下 `Secrets.set` 只保护本次写入的值，旧明文值继续按原格式读取，重新写入该键后使用 DPAPI。旧版 SDK 无法读取新格式。环境变量仍优先。其他平台的 `Secrets` 文件没有此项加密保护。

## 验证

[回归测试](tests/regression.candle) 包括 [RFC 4231](https://www.rfc-editor.org/rfc/rfc4231.html)、[RFC 5869](https://www.rfc-editor.org/rfc/rfc5869.html) 和 [RFC 8032](https://www.rfc-editor.org/rfc/rfc8032.html) 的公开测试向量。还提供 [Windows 密钥保护测试](tests/windows.candle) 和 [加密归档示例](examples/sealed_archive.candle)。

```text
candle run lib/crypto/tests/regression.candle --backend interpreter
candle run lib/crypto/tests/windows.candle
candle build lib/crypto/examples/sealed_archive.candle --target web -o build/secure-archive
```

原生与解释器共用 [candle-crypto](../../crates/candle-crypto/src/lib.rs)，密码学算法调用 ring、RustCrypto 和 BLAKE3 实现。应用无需安装 Rust。更新旧 SDK 时，编译器、运行时与标准库需要配套使用。
