//! Juste assez de H.264 (Annex B) pour reconnaître et découper les images.

/// Positions (début du code de départ, début du NAL).
fn nals(data: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut i = 0;
    std::iter::from_fn(move || {
        while i + 3 < data.len() {
            if data[i..i + 3] == [0, 0, 1] {
                let start = if i > 0 && data[i - 1] == 0 { i - 1 } else { i };
                i += 3;
                return Some((start, i));
            }
            i += 1;
        }
        None
    })
}

/// Vrai si l'image se décode seule (IDR).
pub fn is_keyframe(data: &[u8]) -> bool {
    nals(data).map(|(_, n)| data[n] & 31).find(|t| matches!(t, 1 | 5)) == Some(5)
}

/// Découpe un fichier en images, pour les outils de test.
pub fn access_units(data: &[u8]) -> Vec<&[u8]> {
    let (mut cuts, mut has_picture) = (vec![0], false);
    for (start, n) in nals(data) {
        let kind = data[n] & 31;
        let picture = matches!(kind, 1 | 5);
        let first_slice = picture && data.get(n + 1).is_some_and(|b| b & 0x80 != 0);
        if has_picture && (first_slice || matches!(kind, 6..=9)) {
            cuts.push(start);
            has_picture = false;
        }
        has_picture |= picture;
    }
    cuts.push(data.len());
    cuts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_detects_keyframes() {
        let key = [0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x68, 9, 0, 0, 0, 1, 0x65, 0x88, 7, 0, 0, 1, 0x65, 0x08, 7];
        let delta = [0, 0, 0, 1, 0x41, 0x9A, 7, 7];
        let all = [&key[..], &delta, &delta].concat();
        assert_eq!(access_units(&all), [&key[..], &delta, &delta]);
        assert!(is_keyframe(&key));
        assert!(!is_keyframe(&delta));
    }
}
