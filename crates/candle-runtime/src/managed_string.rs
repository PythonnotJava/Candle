use std::sync::OnceLock;

// A sparse index bounds each scalar lookup to 31 UTF-8 steps after the
// first scan. Pure ASCII requires no offset allocation. Strings passed to
// the renderer as raw bytes never need to build an index.
const STRIDE: usize = 32;

// With the descriptor and tag, this still fits the same 48 bytes as the
// largest non-string payload. Inline bytes live in the non-moving GC object,
// so pointers handed to FFI remain stable for the lifetime of the object.
const INLINE: usize = STRIDE - 1;

pub(super) enum ManagedString {
    Inline {
        bytes: [u8; INLINE],
        size: u8,
        scalars: u8,
    },
    Heap {
        bytes: Box<[u8]>,
        // Empty for ASCII. Otherwise the first word stores the scalar count
        // and subsequent words store the byte offsets of each stride.
        index: OnceLock<Box<[usize]>>,
    },
}

impl From<Vec<u8>> for ManagedString {
    fn from(bytes: Vec<u8>) -> Self {
        if bytes.len() <= INLINE {
            Self::inline(&bytes, &[])
        } else {
            Self::Heap {
                bytes: bytes.into_boxed_slice(),
                index: OnceLock::new(),
            }
        }
    }
}

impl From<&[u8]> for ManagedString {
    fn from(bytes: &[u8]) -> Self {
        if bytes.len() <= INLINE {
            Self::inline(bytes, &[])
        } else {
            Self::Heap {
                bytes: bytes.into(),
                index: OnceLock::new(),
            }
        }
    }
}

impl std::ops::Deref for ManagedString {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Inline { bytes, size, .. } => &bytes[..*size as usize],
            Self::Heap { bytes, .. } => bytes,
        }
    }
}

impl PartialEq for ManagedString {
    fn eq(&self, other: &Self) -> bool {
        self[..] == other[..]
    }
}

impl ManagedString {
    fn inline(left: &[u8], right: &[u8]) -> Self {
        let size = left.len() + right.len();
        let mut bytes = [0; INLINE];
        bytes[..left.len()].copy_from_slice(left);
        bytes[left.len()..size].copy_from_slice(right);
        let scalars = if bytes[..size].is_ascii() {
            size as u8
        } else {
            let mut n = 0;
            let mut byte = 0;
            while byte < size {
                byte += super::utf8_sequence_width(bytes[byte]);
                n += 1;
            }
            n
        };
        Self::Inline {
            bytes,
            size: size as u8,
            scalars,
        }
    }

    pub(super) fn concat(left: &[u8], right: &[u8]) -> Self {
        let size = left.len() + right.len();
        if size <= INLINE {
            return Self::inline(left, right);
        }
        let mut bytes = Vec::with_capacity(size);
        bytes.extend_from_slice(left);
        bytes.extend_from_slice(right);
        bytes.into()
    }

    fn layout(&self) -> (usize, &[usize]) {
        match self {
            Self::Inline { scalars, .. } => (*scalars as usize, &[]),
            Self::Heap { bytes, index } => {
                let words = index.get_or_init(|| {
                    if bytes.is_ascii() {
                        return Box::default();
                    }
                    let mut offsets = vec![0];
                    let mut len = 0;
                    // Use the decoder's step even for malformed raw FFI input.
                    // Every checkpoint must agree with local traversal.
                    let mut byte = 0;
                    while byte < bytes.len() {
                        if len != 0 && len % STRIDE == 0 {
                            offsets.push(byte);
                        }
                        byte += super::utf8_sequence_width(bytes[byte]);
                        len += 1;
                    }
                    offsets[0] = len;
                    offsets.into_boxed_slice()
                });
                match words.split_first() {
                    Some((&len, offsets)) => (len, offsets),
                    None => (bytes.len(), &[]),
                }
            }
        }
    }

    pub(super) fn scalar_len(&self) -> usize {
        self.layout().0
    }

    /// The end position is valid for slicing, not for indexing.
    pub(super) fn offset(&self, scalar: usize) -> Option<usize> {
        let (len, offsets) = self.layout();
        if scalar > len {
            return None;
        }
        if scalar == len {
            return Some(self.len());
        }
        if len == self.len() {
            return Some(scalar);
        }
        let group = scalar / STRIDE;
        let mut byte = if group == 0 { 0 } else { offsets[group - 1] };
        for _ in 0..scalar % STRIDE {
            byte += super::utf8_sequence_width(*self.get(byte)?);
        }
        (byte < self.len()).then_some(byte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_crosses_storage_boundary_without_changing_contents() {
        for size in [0, INLINE - 1, INLINE, INLINE + 1, 128] {
            let left = "x".repeat(size);
            let joined = ManagedString::concat(left.as_bytes(), b"y");
            assert_eq!(
                matches!(joined, ManagedString::Inline { .. }),
                size < INLINE
            );
            assert_eq!(&joined[..], format!("{left}y").as_bytes());
            assert_eq!(joined.scalar_len(), size + 1);
            assert!(joined == ManagedString::from(format!("{left}y").as_bytes()));
        }
    }

    #[test]
    fn sparse_offsets_agree_with_scalar_iteration() {
        for s in [
            String::new(),
            "a".repeat(INLINE),
            "烛a😀é".repeat(3),
            "烛a😀é".repeat(4),
            "a".repeat(4097),
            "烛a😀é".repeat(1024),
        ] {
            let text = ManagedString::from(s.as_bytes().to_vec());
            if let ManagedString::Heap { index, .. } = &text {
                assert!(index.get().is_none());
            }
            for (i, (byte, _)) in s.char_indices().enumerate() {
                assert_eq!(text.offset(i), Some(byte));
            }
            let n = s.chars().count();
            assert_eq!(text.scalar_len(), n);
            assert_eq!(text.offset(n), Some(s.len()));
            assert_eq!(text.offset(n + 1), None);
            assert_eq!(text.offset(usize::MAX), None);
        }
    }
}
