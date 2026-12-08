use std::fs;
use std::path::{Path, PathBuf};

use crate::sh::Result;

pub const FLAG: &str = "--image";

// An image named for option n, or for the question as a whole; the option is 0-based, as a question's comment marks are.
#[derive(Debug, PartialEq)]
pub struct Named {
    pub option: Option<usize>,
    pub file: PathBuf,
}

fn resolve(base: &Path, path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => base.join(path),
    }
}

fn is_image(file: &Path) -> bool {
    use image::ImageFormat::{Gif, Jpeg, Png, WebP};
    let mut head = [0u8; 32];
    let read = fs::File::open(file).and_then(|mut opened| std::io::Read::read(&mut opened, &mut head)).unwrap_or(0);
    matches!(image::guess_format(&head[..read]), Ok(Png | Jpeg | Gif | WebP)) && crate::board::images::decode_image(file).is_some()
}

// Each --image is "<path>" for the question or "<n>:<path>" for option n; a file that is missing or that the board would not decode is refused, so the user never meets a question whose picture is gone.
pub fn parse(specs: &[&str], options: usize, base: &Path) -> Result<Vec<Named>> {
    let mut named: Vec<Named> = Vec::new();
    for spec in specs {
        let spec = spec.trim();
        let (option, path) = match spec.split_once(':') {
            Some((number, path)) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => {
                let at: usize = number.parse().ok().filter(|n| (1..=options).contains(n))
                    .ok_or(format!("{FLAG} \"{spec}\" names option {number}, but the question has options 1 to {options}"))?;
                (Some(at - 1), path.trim())
            }
            _ => (None, spec),
        };
        if path.is_empty() {
            return Err(format!("{FLAG} needs an image file: {FLAG} <path> for the question, {FLAG} <n>:<path> for option n"));
        }
        let file = resolve(base, path);
        if !file.is_file() {
            return Err(format!("{FLAG}: no file at {}; save the screenshot there first, or fix the path", file.display()));
        }
        if !is_image(&file) {
            return Err(format!("{FLAG}: {} is no PNG, JPEG, GIF or WebP image the board can show, of at most 8192 pixels a side and 20 MB", file.display()));
        }
        if named.iter().any(|kept| kept.option == option) {
            return Err(match option {
                Some(at) => format!("{FLAG}: option {} has an image already; one image per option", at + 1),
                None => format!("{FLAG}: the question has an image already; one for the question, and one per option with {FLAG} <n>:<path>"),
            });
        }
        named.push(Named { option, file });
    }
    named.sort_by_key(|image| image.option.map_or(0, |at| at + 1));
    Ok(named)
}

pub fn dir(state: &Path, id: &str) -> PathBuf {
    state.join("questions").join(id)
}

// The task's scratchpad can be cleaned away before the user reads the question, so each image is copied beside it in kebbie's state.
pub fn keep(state: &Path, id: &str, named: &[Named]) -> Result<Vec<(Option<usize>, String)>> {
    let own = dir(state, id);
    named.iter().map(|image| {
        let name = image.file.file_name().map_or_else(|| "image".to_string(), |name| name.to_string_lossy().into_owned());
        let copy = own.join(format!("{}-{name}", image.option.map_or_else(|| "question".to_string(), |at| (at + 1).to_string())));
        fs::create_dir_all(&own).and_then(|_| fs::copy(&image.file, &copy)).map_err(|error| format!("{FLAG}: copying {} into kebbie's state: {error}", image.file.display()))?;
        Ok((image.option, copy.display().to_string()))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(at: &Path) {
        image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3])).save(at).unwrap();
    }

    #[test]
    fn an_image_is_named_for_the_question_or_an_option_and_kept_beside_the_question() {
        let dir = crate::sh::test_dir("question-images");
        png(&dir.join("strip.png"));
        png(&dir.join("row.png"));
        let named = parse(&["2:row.png", "strip.png"], 2, &dir).unwrap();
        assert_eq!(named, vec![Named { option: None, file: dir.join("strip.png") }, Named { option: Some(1), file: dir.join("row.png") }], "the question's image first, then by option");
        let state = dir.join("state");
        let kept = keep(&state, "q1", &named).unwrap();
        assert_eq!(kept, vec![(None, state.join("questions/q1/question-strip.png").display().to_string()), (Some(1), state.join("questions/q1/2-row.png").display().to_string())]);
        fs::remove_file(dir.join("row.png")).unwrap();
        assert!(Path::new(&kept[1].1).is_file(), "the copy outlives the task's own file");
    }

    #[test]
    fn a_missing_file_one_the_board_would_not_decode_an_option_out_of_range_and_a_second_image_are_refused() {
        let dir = crate::sh::test_dir("question-images-refused");
        png(&dir.join("look.png"));
        fs::write(dir.join("notes.png"), "not an image").unwrap();
        fs::write(dir.join("cut.png"), &fs::read(dir.join("look.png")).unwrap()[..40]).unwrap();
        for (specs, said) in [
            (vec!["gone.png"], "no file at"),
            (vec!["notes.png"], "no PNG, JPEG, GIF or WebP"),
            (vec!["cut.png"], "no PNG, JPEG, GIF or WebP"),
            (vec!["3:look.png"], "options 1 to 2"),
            (vec!["0:look.png"], "options 1 to 2"),
            (vec!["1:look.png", "1:look.png"], "option 1 has an image already"),
            (vec!["1:"], "needs an image file"),
        ] {
            let refusal = parse(&specs, 2, &dir).unwrap_err();
            assert!(refusal.contains(said), "{specs:?}: {refusal}");
        }
    }
}
