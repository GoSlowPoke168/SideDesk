//! Puts a picture behind all windows of an X11 display, in the display's own language because no program for it may be there.

use sidedesk_win::Size;
use std::io::{self, Error, Read, Write};

/// `pixels`: rows from the top, 4 bytes a pixel: blue, green, red and one unused. Returns when the display has drawn it.
pub fn draw(from: &mut impl Read, to: &mut impl Write, pixels: &[u8], size: Size) -> io::Result<()> {
    to.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    to.flush()?;
    let head = read(from, 8)?;
    let about = read(from, usize::from(u16::from_le_bytes([head[6], head[7]])) * 4)?;
    if head[0] != 1 {
        return Err(Error::other("the display refused the connection"));
    }
    let bytes = |at: usize, count: usize| about.get(at..at + count).ok_or_else(|| Error::other("the display said too little"));
    let short = |at| bytes(at, 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let long = |at| bytes(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let screen = 32 + short(16)?.div_ceil(4) * 4 + usize::from(bytes(21, 1)?[0]) * 8;
    let (root, depth) = (long(screen)?, bytes(screen + 38, 1)?[0]);
    let (picture, brush) = (long(4)?, long(4)? + 1);
    if !matches!(depth, 24 | 32) {
        return Err(Error::other(format!("the display has {depth} bits a pixel")));
    }

    let (width, height) = (size.width as u32, size.height as u32);
    let row = width as usize * 4;
    ask(to, 53, depth, &[picture, root, width | height << 16], &[])?; // CreatePixmap
    ask(to, 55, 0, &[brush, picture, 0], &[])?; // CreateGC
    let most = (short(18)? * 4).saturating_sub(24) / row;
    if most == 0 {
        return Err(Error::other("the display takes too little at a time"));
    }
    let mut y = 0;
    for rows in pixels[..row * height as usize].chunks(most * row) {
        let count = (rows.len() / row) as u32;
        ask(to, 72, 2, &[picture, brush, width | count << 16, y << 16, u32::from(depth) << 8], rows)?; // PutImage
        y += count;
    }
    ask(to, 2, 0, &[root, 1, picture], &[])?; // ChangeWindowAttributes: the background
    ask(to, 61, 0, &[root, 0, 0], &[])?; // ClearArea: all of it
    ask(to, 43, 0, &[], &[])?; // GetInputFocus, only because it is answered
    to.flush()?;
    if read(from, 32)?[0] != 1 {
        return Err(Error::other("the display refused the picture"));
    }
    Ok(())
}

fn ask(to: &mut impl Write, what: u8, detail: u8, words: &[u32], data: &[u8]) -> io::Result<()> {
    let length = ((4 + words.len() * 4 + data.len()) / 4) as u16;
    let mut head = vec![what, detail];
    head.extend(length.to_le_bytes());
    head.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    to.write_all(&head)?;
    to.write_all(data)
}

fn read(from: &mut impl Read, count: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; count];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size { width: 4, height: 5 };

    /// What a display says of itself first: a vendor name of 5 letters, two picture formats and one screen.
    fn greeting(depth: u8, longest: u16) -> Vec<u8> {
        let mut about = vec![0; 32 + 8 + 2 * 8 + 40];
        about[4..8].copy_from_slice(&0x20_0000u32.to_le_bytes());
        about[16] = 5;
        about[18..20].copy_from_slice(&longest.to_le_bytes());
        about[20..22].copy_from_slice(&[1, 2]);
        about[56..60].copy_from_slice(&0x4adu32.to_le_bytes());
        about[56 + 38] = depth;
        let mut all = vec![1, 0, 11, 0, 0, 0, (about.len() / 4) as u8, 0];
        all.extend(about);
        all
    }

    fn drawn(answers: Vec<u8>, pixels: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let mut sent = Vec::new();
        draw(&mut answers.as_slice(), &mut sent, pixels, SIZE)?;
        assert_eq!(sent[..12], [b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let (mut rest, mut asked) = (&sent[12..], Vec::new());
        while !rest.is_empty() {
            let (one, more) = rest.split_at(usize::from(u16::from_le_bytes([rest[2], rest[3]])) * 4);
            asked.push(one.to_vec());
            rest = more;
        }
        Ok(asked)
    }

    fn done(first: u8) -> Vec<u8> {
        let mut done = vec![0; 32];
        done[0] = first;
        done
    }

    #[test]
    fn the_picture_goes_in_pieces_and_becomes_the_background() {
        let pixels: Vec<u8> = (0..4 * 5 * 4).collect();
        // 14 words: room for 2 rows of 4 pixels after the 6 words in front.
        let asked = drawn([greeting(24, 14), done(1)].concat(), &pixels).unwrap();
        assert_eq!(asked.iter().map(|a| a[0]).collect::<Vec<_>>(), [53, 55, 72, 72, 72, 2, 61, 43]);
        assert_eq!(asked[0], [53, 24, 4, 0, 0, 0, 0x20, 0, 0xad, 4, 0, 0, 4, 0, 5, 0]);
        assert_eq!(asked[3][..24], [72, 2, 14, 0, 0, 0, 0x20, 0, 1, 0, 0x20, 0, 4, 0, 2, 0, 0, 0, 2, 0, 0, 24, 0, 0]);
        assert_eq!(asked.iter().filter(|a| a[0] == 72).flat_map(|a| a[24..].to_vec()).collect::<Vec<_>>(), pixels);
        assert_eq!(asked[5], [2, 0, 4, 0, 0xad, 4, 0, 0, 1, 0, 0, 0, 0, 0, 0x20, 0]);
    }

    #[test]
    fn a_display_that_refuses_is_an_error() {
        let answers = [
            vec![0, 0, 11, 0, 0, 0, 0, 0],
            vec![1, 0, 11, 0, 0, 0, 1, 0, 0, 0, 0, 0],
            [greeting(16, 100), done(1)].concat(),
            [greeting(24, 100), done(0)].concat(),
            [greeting(24, 8), done(1)].concat(),
            greeting(24, 100),
        ];
        for answer in answers {
            assert!(drawn(answer, &[0; 80]).is_err());
        }
    }
}
