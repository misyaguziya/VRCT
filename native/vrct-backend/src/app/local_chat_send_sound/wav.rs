use std::ops::Range;

pub(crate) const ASSETS: [(&str, &str, &[u8]); 3] = [
    ("message_pop", "local_chat_send_sound_message_pop.wav", include_bytes!("../local_chat_send_sound_message_pop.wav")),
    ("message_swoosh", "local_chat_send_sound_swoosh.wav", include_bytes!("../local_chat_send_sound_swoosh.wav")),
    ("ui_bubble", "local_chat_send_sound_bubble.wav", include_bytes!("../local_chat_send_sound_bubble.wav")),
];

/// Validate the format used for send sounds and locate the signed PCM samples.
pub(crate) fn pcm16_data_range(wav: &[u8]) -> Result<Range<usize>, &'static str> {
    let header = wav.get(..12).ok_or("truncated RIFF header")?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err("missing RIFF/WAVE signature");
    }
    let riff_size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    if riff_size.checked_add(8) != Some(wav.len()) {
        return Err("RIFF length does not match the file");
    }

    let mut cursor = 12;
    let mut frame_size = None;
    let mut data = None;
    while cursor < wav.len() {
        let header = wav[cursor..].get(..8).ok_or("truncated chunk header")?;
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let start = cursor + 8;
        let end = start.checked_add(size).filter(|&end| end <= wav.len()).ok_or("truncated chunk")?;
        cursor = end.checked_add(size % 2).filter(|&end| end <= wav.len()).ok_or("missing chunk padding")?;

        match &header[..4] {
            b"fmt " if frame_size.is_none() => frame_size = Some(pcm16_frame_size(&wav[start..end])?),
            b"fmt " => return Err("duplicate fmt chunk"),
            b"data" if data.is_none() => {
                let frame_size = frame_size.ok_or("data chunk precedes fmt")?;
                if size == 0 || size % frame_size != 0 {
                    return Err("data chunk must contain whole, nonempty PCM frames");
                }
                data = Some(start..end);
            }
            b"data" => return Err("duplicate data chunk"),
            _ => {}
        }
    }
    data.ok_or("missing data chunk")
}

fn pcm16_frame_size(fmt: &[u8]) -> Result<usize, &'static str> {
    let fmt = fmt.get(..16).ok_or("truncated fmt chunk")?;
    if fmt[..2] != [1, 0] || fmt[14..16] != [16, 0] {
        return Err("fmt must specify 16-bit WAVE_FORMAT_PCM (tag 1)");
    }
    let channels = u16::from_le_bytes(fmt[2..4].try_into().unwrap());
    let sample_rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
    let byte_rate = u32::from_le_bytes(fmt[8..12].try_into().unwrap());
    let block_align = u16::from_le_bytes(fmt[12..14].try_into().unwrap());
    if channels == 0 || sample_rate == 0 || channels.checked_mul(2) != Some(block_align)
        || sample_rate.checked_mul(u32::from(block_align)) != Some(byte_rate)
    {
        return Err("inconsistent PCM channel count, sample rate, or frame size");
    }
    Ok(usize::from(block_align))
}
