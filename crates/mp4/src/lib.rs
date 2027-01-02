//! H.264 のコマを並べた MP4 の見出し。コマの中身は受け取らず、見出しの後ろに続けて置いてもらう

const MILLIS: u32 = 1000;
const UNITY_MATRIX: [u32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];
const UNDETERMINED_LANGUAGE: u16 = 0x55C4;
const DPI_72: u32 = 72 << 16;
const TRACK: u32 = 1;

pub struct Track<'a> {
    pub width: u16,
    pub height: u16,
    pub fps: u32,
    /// AVCDecoderConfigurationRecord
    pub decoder_config: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub bytes: u32,
    pub key: bool,
    /// 何コマ目に見せるか。並びは復号する順で、見せる順と違うことがある
    pub shown_at: u32,
}

/// 続けて `samples` の順に中身を置くと、再生できるファイルになる
pub fn header(track: &Track<'_>, samples: &[Sample]) -> Result<Vec<u8>, String> {
    if samples.is_empty() {
        return Err("動画のコマがありません".to_owned());
    }
    let file_type = boxed(
        b"ftyp",
        &[b"isom", &0x200u32.to_be_bytes(), b"isomiso2avc1mp41"],
    );
    let movie_len = movie(track, samples, 0).len();
    let first_sample = file_type.len() + movie_len + 8;
    let data_len = samples
        .iter()
        .try_fold(8u32, |sum, s| sum.checked_add(s.bytes))
        .filter(|len| len.checked_add(first_sample as u32).is_some())
        .ok_or("動画が大きすぎます(4GB まで)")?;
    let mut out = file_type;
    out.extend(movie(track, samples, first_sample as u32));
    out.extend(data_len.to_be_bytes());
    out.extend(b"mdat");
    Ok(out)
}

fn movie(track: &Track<'_>, samples: &[Sample], first_sample: u32) -> Vec<u8> {
    let frames = samples.len() as u32;
    let media_time = frames * MILLIS;
    let time_scale = track.fps * MILLIS;
    let movie_header = full_box(
        b"mvhd",
        0,
        0,
        &[
            &words(&[0, 0, time_scale, media_time, 0x1_0000]),
            &0x0100u16.to_be_bytes(),
            &[0; 10],
            &words(&UNITY_MATRIX),
            &[0; 24],
            &words(&[TRACK + 1]),
        ],
    );
    let track_header = full_box(
        b"tkhd",
        0,
        3,
        &[
            &words(&[0, 0, TRACK, 0, media_time, 0, 0, 0, 0]),
            &words(&UNITY_MATRIX),
            &words(&[u32::from(track.width) << 16, u32::from(track.height) << 16]),
        ],
    );
    let media_header = full_box(
        b"mdhd",
        0,
        0,
        &[
            &words(&[0, 0, time_scale, media_time]),
            &UNDETERMINED_LANGUAGE.to_be_bytes(),
            &[0; 2],
        ],
    );
    let handler = full_box(
        b"hdlr",
        0,
        0,
        &[&[0; 4], b"vide", &[0; 12], b"VideoHandler\0"],
    );
    let video_header = full_box(b"vmhd", 0, 1, &[&[0; 8]]);
    let same_file = full_box(b"url ", 0, 1, &[]);
    let data_info = boxed(
        b"dinf",
        &[&full_box(b"dref", 0, 0, &[&words(&[1]), &same_file])],
    );
    let media_info = boxed(
        b"minf",
        &[
            &video_header,
            &data_info,
            &sample_table(track, samples, first_sample),
        ],
    );
    let media = boxed(b"mdia", &[&media_header, &handler, &media_info]);
    let track = boxed(b"trak", &[&track_header, &media]);
    boxed(b"moov", &[&movie_header, &track])
}

fn sample_table(track: &Track<'_>, samples: &[Sample], first_sample: u32) -> Vec<u8> {
    let count = samples.len() as u32;
    let coding = boxed(
        b"avc1",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 16],
            &track.width.to_be_bytes(),
            &track.height.to_be_bytes(),
            &words(&[DPI_72, DPI_72, 0]),
            &1u16.to_be_bytes(),
            &[0; 32],
            &24u16.to_be_bytes(),
            &u16::MAX.to_be_bytes(),
            &boxed(b"avcC", &[track.decoder_config]),
        ],
    );
    let descriptions = full_box(b"stsd", 0, 0, &[&words(&[1]), &coding]);
    let times = full_box(b"stts", 0, 0, &[&words(&[1, count, MILLIS])]);
    let key_numbers: Vec<u32> = (1..)
        .zip(samples)
        .filter(|(_, s)| s.key)
        .map(|(number, _)| number)
        .collect();
    let keys = full_box(
        b"stss",
        0,
        0,
        &[&words(&[key_numbers.len() as u32]), &words(&key_numbers)],
    );
    let chunks = full_box(b"stsc", 0, 0, &[&words(&[1, 1, count, 1])]);
    let sizes: Vec<u32> = samples.iter().map(|s| s.bytes).collect();
    let sizes = full_box(b"stsz", 0, 0, &[&words(&[0, count]), &words(&sizes)]);
    let offsets = full_box(b"stco", 0, 0, &[&words(&[1, first_sample])]);
    boxed(
        b"stbl",
        &[
            &descriptions,
            &times,
            &shown_times(samples),
            &keys,
            &chunks,
            &sizes,
            &offsets,
        ],
    )
}

fn shown_times(samples: &[Sample]) -> Vec<u8> {
    let in_order = (0..).zip(samples).all(|(i, s)| s.shown_at == i);
    if in_order {
        return Vec::new();
    }
    let entries: Vec<u32> = (0i64..)
        .zip(samples)
        .flat_map(|(i, s)| {
            let offset = (i64::from(s.shown_at) - i) * i64::from(MILLIS);
            [1, offset as i32 as u32]
        })
        .collect();
    full_box(
        b"ctts",
        1,
        0,
        &[&words(&[samples.len() as u32]), &words(&entries)],
    )
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, parts: &[&[u8]]) -> Vec<u8> {
    let head = (u32::from(version) << 24 | flags).to_be_bytes();
    let parts: Vec<&[u8]> = std::iter::once(&head[..])
        .chain(parts.iter().copied())
        .collect();
    boxed(kind, &parts)
}

fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let len = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend((len as u32).to_be_bytes());
    out.extend(kind);
    for part in parts {
        out.extend(*part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: Track<'_> = Track {
        width: 512,
        height: 768,
        fps: 30,
        decoder_config: &[1, 2, 3, 4],
    };

    fn sample(bytes: u32, key: bool, shown_at: u32) -> Sample {
        Sample {
            bytes,
            key,
            shown_at,
        }
    }

    fn body<'a>(file: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
        let Some((kind, rest)) = path.split_first() else {
            return Some(file);
        };
        let mut at = 0;
        while at + 8 <= file.len() {
            let len = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            if &file[at + 4..at + 8] == *kind {
                return body(&file[at + 8..(at + len).min(file.len())], rest);
            }
            at += len;
        }
        None
    }

    fn table(file: &[u8], kind: &[u8; 4]) -> Option<Vec<u32>> {
        let body = body(file, &[b"moov", b"trak", b"mdia", b"minf", b"stbl", kind])?;
        Some(
            body[4..]
                .chunks_exact(4)
                .map(|w| u32::from_be_bytes(w.try_into().unwrap()))
                .collect(),
        )
    }

    #[test]
    fn samples_start_right_after_the_header() {
        let samples = [
            sample(10, true, 0),
            sample(20, false, 1),
            sample(5, true, 2),
        ];
        let file = header(&TRACK, &samples).unwrap();
        assert_eq!(table(&file, b"stco").unwrap(), [1, file.len() as u32]);
        assert_eq!(table(&file, b"stsz").unwrap(), [0, 3, 10, 20, 5]);
        assert_eq!(table(&file, b"stss").unwrap(), [2, 1, 3]);
        assert_eq!(table(&file, b"ctts"), None);
        let data_len = file[file.len() - 8..file.len() - 4].try_into().unwrap();
        assert_eq!(u32::from_be_bytes(data_len), 8 + 35);
    }

    #[test]
    fn samples_decoded_out_of_order_carry_their_shown_time() {
        let samples = [sample(1, true, 0), sample(1, false, 2), sample(1, false, 1)];
        let file = header(&TRACK, &samples).unwrap();
        let back = -1000i32 as u32;
        assert_eq!(table(&file, b"ctts").unwrap(), [3, 1, 0, 1, 1000, 1, back]);
    }

    #[test]
    fn rejects_what_does_not_fit() {
        assert!(header(&TRACK, &[]).is_err());
        let huge = [sample(u32::MAX, true, 0), sample(1, false, 1)];
        assert!(header(&TRACK, &huge).is_err());
        assert!(header(&TRACK, &[sample(u32::MAX - 20, true, 0)]).is_err());
    }
}
