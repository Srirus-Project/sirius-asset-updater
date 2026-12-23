// Synthetic v22 serialized Texture2D: Unity 2022.3, inline RGBA32, one mip.
// Field ordering cross-checked against unity-rs-core 0.5.1's public parser/oracle fixtures.
// No game data; fixed 16x32 two-color/alpha pixels make vertical orientation observable.
pub(in crate::export) fn synthetic_texture() -> (Vec<u8>, Vec<u8>) {
    fn ints(out: &mut Vec<u8>, values: &[i32]) {
        for value in values {
            out.extend(value.to_le_bytes());
        }
    }
    let pixels = [[255, 0, 0, 128].repeat(256), [0, 0, 255, 64].repeat(256)].concat();
    let mut body = Vec::new();
    ints(&mut body, &[4]);
    body.extend(b"test"); // aligned name
    ints(&mut body, &[0, 0, 16, 32, pixels.len() as i32, 0, 4, 1]);
    body.extend([1, 0, 0, 0]); // readable/preprocessed/mip-limit and padding
    ints(&mut body, &[0, 0, 0, 1, 2]); // mip-limit group, streaming flag+priority, image count, dimension
    body.extend([0; 24]); // GL settings
    ints(&mut body, &[0, 0, 0, pixels.len() as i32]); // lightmap/color space/platform blob/data length
    body.extend(&pixels);
    body.extend([0; 16]); // empty streaming offset/size/path
    let mut metadata = b"2022.3.62f1\0".to_vec();
    ints(&mut metadata, &[13]);
    metadata.push(0); // player target, no type tree
    ints(&mut metadata, &[1, 28]);
    metadata.push(0); // one Texture2D type
    metadata.extend((-1_i16).to_le_bytes());
    metadata.extend([0; 16]);
    ints(&mut metadata, &[1]); // one object
    while !(metadata.len() + 48).is_multiple_of(4) {
        metadata.push(0);
    }
    metadata.extend(7_i64.to_le_bytes());
    metadata.extend(0_i64.to_le_bytes());
    ints(&mut metadata, &[body.len() as i32, 0, 0, 0, 0]);
    metadata.push(0);
    let offset = (48 + metadata.len()).next_multiple_of(16);
    let mut bytes = vec![0; 48];
    bytes[8..12].copy_from_slice(&22_u32.to_be_bytes());
    bytes[20..24].copy_from_slice(&(metadata.len() as u32).to_be_bytes());
    bytes[24..32].copy_from_slice(&((offset + body.len()) as u64).to_be_bytes());
    bytes[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
    bytes.extend(metadata);
    bytes.resize(offset, 0);
    bytes.extend(body);
    (bytes, pixels)
}
// The same Texture2D with no image bytes, as Unity ships dynamic font atlases.
pub(in crate::export) fn synthetic_empty_texture() -> Vec<u8> {
    fn ints(out: &mut Vec<u8>, values: &[i32]) {
        for value in values {
            out.extend(value.to_le_bytes());
        }
    }
    let mut body = Vec::new();
    ints(&mut body, &[4]);
    body.extend(b"test");
    ints(&mut body, &[0, 0, 16, 32, 0, 0, 4, 1]);
    body.extend([1, 0, 0, 0]);
    ints(&mut body, &[0, 0, 0, 1, 2]);
    body.extend([0; 24]);
    ints(&mut body, &[0, 0, 0, 0]);
    body.extend([0; 16]);
    let mut metadata = b"2022.3.62f1\0".to_vec();
    ints(&mut metadata, &[13]);
    metadata.push(0);
    ints(&mut metadata, &[1, 28]);
    metadata.push(0);
    metadata.extend((-1_i16).to_le_bytes());
    metadata.extend([0; 16]);
    ints(&mut metadata, &[1]);
    while !(metadata.len() + 48).is_multiple_of(4) {
        metadata.push(0);
    }
    metadata.extend(7_i64.to_le_bytes());
    metadata.extend(0_i64.to_le_bytes());
    ints(&mut metadata, &[body.len() as i32, 0, 0, 0, 0]);
    metadata.push(0);
    let offset = (48 + metadata.len()).next_multiple_of(16);
    let mut bytes = vec![0; 48];
    bytes[8..12].copy_from_slice(&22_u32.to_be_bytes());
    bytes[20..24].copy_from_slice(&(metadata.len() as u32).to_be_bytes());
    bytes[24..32].copy_from_slice(&((offset + body.len()) as u64).to_be_bytes());
    bytes[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
    bytes.extend(metadata);
    bytes.resize(offset, 0);
    bytes.extend(body);
    bytes
}
pub(in crate::export) fn synthetic_texture_array(
    streamed: bool,
    stripped: bool,
    graphics_format: i32,
) -> (Vec<u8>, [Vec<u8>; 2], Vec<u8>) {
    fn int(out: &mut Vec<u8>, n: i32) {
        out.extend(n.to_le_bytes());
    }
    fn string(out: &mut Vec<u8>, text: &str) {
        int(out, text.len() as i32);
        out.extend(text.as_bytes());
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    let layers = [
        vec![255, 0, 0, 128, 0, 255, 0, 255, 0, 0, 255, 64, 9, 8, 7, 6],
        vec![
            1, 2, 3, 4, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150,
        ],
    ];
    // Each layer contains mip0 followed by its own mip1; the latter must not become a layer.
    let payload = [
        layers[0].clone(),
        vec![7, 7, 7, 255],
        layers[1].clone(),
        vec![8, 8, 8, 255],
    ]
    .concat();
    let version = if stripped {
        "2023.2.0f1"
    } else {
        "2022.3.62f1"
    };
    let mut body = Vec::new();
    string(&mut body, "../../array");
    body.extend(vec![0; if stripped { 4 } else { 8 }]); // versioned Texture base, aligned
    for n in [1, graphics_format, 2, 2, 2, 2] {
        int(&mut body, n);
    }
    if stripped {
        int(&mut body, 1);
    }
    int(&mut body, payload.len() as i32);
    body.extend([0; 24]);
    int(&mut body, 0);
    body.extend([1, 0, 0, 0]);
    if streamed {
        int(&mut body, 0);
        body.extend(3_i64.to_le_bytes());
        int(&mut body, payload.len() as i32);
        string(&mut body, "array.resS");
    } else {
        int(&mut body, payload.len() as i32);
        body.extend(&payload);
    }
    let mut metadata = version.as_bytes().to_vec();
    metadata.push(0);
    int(&mut metadata, 13);
    metadata.push(0);
    int(&mut metadata, 1);
    int(&mut metadata, 187);
    metadata.push(0);
    metadata.extend((-1_i16).to_le_bytes());
    metadata.extend([0; 16]);
    int(&mut metadata, 1);
    while !(metadata.len() + 48).is_multiple_of(4) {
        metadata.push(0);
    }
    metadata.extend(41_i64.to_le_bytes());
    metadata.extend(0_i64.to_le_bytes());
    for n in [body.len() as i32, 0, 0, 0, 0] {
        int(&mut metadata, n);
    }
    metadata.push(0);
    let offset = (48 + metadata.len()).next_multiple_of(16);
    let mut file = vec![0; 48];
    file[8..12].copy_from_slice(&22_u32.to_be_bytes());
    file[20..24].copy_from_slice(&(metadata.len() as u32).to_be_bytes());
    file[24..32].copy_from_slice(&((offset + body.len()) as u64).to_be_bytes());
    file[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
    file.extend(metadata);
    file.resize(offset, 0);
    file.extend(body);
    (file, layers, payload)
}
// Synthetic named-object records; payloads are opaque markers, not playable media.
pub(in crate::export) fn synthetic_unity_media(
    class: i32,
    external: bool,
    hostile: bool,
    modern_movie: bool,
) -> (Vec<u8>, Vec<u8>) {
    fn int(out: &mut Vec<u8>, n: i32) {
        out.extend(n.to_le_bytes());
    }
    fn string(out: &mut Vec<u8>, s: &str) {
        int(out, s.len() as i32);
        out.extend(s.as_bytes());
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    let payload = b"synthetic-encoded-media-payload".to_vec();
    let mut body = Vec::new();
    string(&mut body, "../../unsafe-name");
    let version = if class == 152 && !modern_movie {
        "2018.4.0f1"
    } else {
        "2022.3.62f1"
    };
    if class == 152 {
        body.extend([0; 8]); // texture fallback block, aligned
        body.extend([1, 0, 0, 0]);
        body.extend([0; 12]); // loop, null AudioClip PPtr
        int(&mut body, payload.len() as i32);
        body.extend(&payload);
    } else {
        if class == 83 {
            for n in [1, 1, 48000, 16, 0, 0, 0] {
                int(&mut body, n);
            }
            body.extend([1, 0, 1, 0]);
        } else {
            string(
                &mut body,
                if hostile {
                    "../../source.bad;name"
                } else {
                    "../../source.mp4"
                },
            );
            for n in [0, 0, 16, 16, 1, 1] {
                int(&mut body, n);
            }
            body.extend(30_f64.to_le_bytes());
            body.extend(1_u64.to_le_bytes());
            for _ in 0..5 {
                int(&mut body, 0);
            } // format and four empty arrays
        }
        string(&mut body, if external { "media.resS" } else { "" });
        body.extend((if external { 2_u64 } else { 0 }).to_le_bytes());
        body.extend((payload.len() as u64).to_le_bytes());
        if class == 83 {
            int(&mut body, 1);
        } else {
            body.extend([0, 1]);
        }
        if !external {
            body.extend(&payload);
        }
    }
    let mut metadata = version.as_bytes().to_vec();
    metadata.push(0);
    int(&mut metadata, 13);
    metadata.push(0);
    int(&mut metadata, 1);
    int(&mut metadata, class);
    metadata.push(0);
    metadata.extend((-1_i16).to_le_bytes());
    metadata.extend([0; 16]);
    int(&mut metadata, 1);
    while !(metadata.len() + 48).is_multiple_of(4) {
        metadata.push(0);
    }
    metadata.extend(29_i64.to_le_bytes());
    metadata.extend(0_i64.to_le_bytes());
    for n in [body.len() as i32, 0, 0, 0, 0] {
        int(&mut metadata, n);
    }
    metadata.push(0);
    let offset = (48 + metadata.len()).next_multiple_of(16);
    let mut file = vec![0; 48];
    file[8..12].copy_from_slice(&22_u32.to_be_bytes());
    file[20..24].copy_from_slice(&(metadata.len() as u32).to_be_bytes());
    file[24..32].copy_from_slice(&((offset + body.len()) as u64).to_be_bytes());
    file[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
    file.extend(metadata);
    file.resize(offset, 0);
    file.extend(body);
    (file, payload)
}
// Synthetic v22 file with an explicit two-node type tree and a single i32 value.
pub(in crate::export) fn synthetic_typed_object() -> Vec<u8> {
    fn i(out: &mut Vec<u8>, value: i32) {
        out.extend(value.to_le_bytes());
    }
    let mut metadata = b"2022.3.62f1\0".to_vec();
    i(&mut metadata, 13);
    metadata.push(1); // player, enabled type tree
    i(&mut metadata, 1);
    i(&mut metadata, 12345); // synthetic class with no built-in decoder
    metadata.push(0);
    metadata.extend((-1_i16).to_le_bytes());
    metadata.extend([0; 16]);
    let strings = b"TestObject\0Base\0int\0value\0";
    i(&mut metadata, 2);
    i(&mut metadata, strings.len() as i32);
    for (level, ty, name, index) in [(0u8, 0, 11, 0), (1, 16, 20, 1)] {
        metadata.extend(1_u16.to_le_bytes());
        metadata.extend([level, 0]);
        for n in [ty, name, 4, index, 0] {
            i(&mut metadata, n);
        }
        metadata.extend(0_u64.to_le_bytes());
    }
    metadata.extend(strings);
    i(&mut metadata, 0); // no type dependencies
    i(&mut metadata, 1);
    while !(metadata.len() + 48).is_multiple_of(4) {
        metadata.push(0);
    }
    metadata.extend(19_i64.to_le_bytes());
    metadata.extend(0_i64.to_le_bytes());
    for n in [4, 0, 0, 0, 0] {
        i(&mut metadata, n);
    }
    metadata.push(0);
    let offset = (48 + metadata.len()).next_multiple_of(16);
    let mut file = vec![0; 48];
    file[8..12].copy_from_slice(&22_u32.to_be_bytes());
    file[20..24].copy_from_slice(&(metadata.len() as u32).to_be_bytes());
    file[24..32].copy_from_slice(&((offset + 4) as u64).to_be_bytes());
    file[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
    file.extend(metadata);
    file.resize(offset, 0);
    file.extend(42_i32.to_le_bytes());
    file
}
