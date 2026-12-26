use crate::prelude::shared_shaders;

pub(super) struct ShaderSource {
    name: String,
    text: String,
    files: Vec<(String, usize)>,
}

impl ShaderSource {
    pub(super) fn concat(
        name: &str,
        prelude: &str,
        read: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Self, String> {
        let mut text = prelude.to_owned();
        let mut files = Vec::new();
        for file in shared_shaders(name).iter().copied().chain([name]) {
            files.push((file.to_owned(), text.matches('\n').count()));
            text.push_str(&read(file)?);
            text.push('\n');
        }
        Ok(Self {
            name: name.to_owned(),
            text,
            files,
        })
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    fn locate(&self, line: usize) -> Option<(&str, usize)> {
        self.files
            .iter()
            .rev()
            .find(|(_, before)| line > *before)
            .map(|(file, before)| (file.as_str(), line - before))
    }
}

/// wgpu はメッセージにモジュールの label(= ファイル名)を入れる
pub(super) fn describe_error(msg: &str, sources: &[ShaderSource]) -> String {
    let Some(source) = sources.iter().find(|s| msg.contains(s.name())) else {
        return msg.to_owned();
    };
    msg.lines()
        .map(|line| remap_error_line(line, source))
        .collect::<Vec<_>>()
        .join("\n")
}

/// naga/codespan の2形式(`wgsl:LINE:COL` とコードフレームのガター `␠LINE␠│`)。想定外の形式の行は変更しない
fn remap_error_line(line: &str, source: &ShaderSource) -> String {
    if let Some(idx) = line.find("wgsl:") {
        let rest = &line[idx + "wgsl:".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Some((file, n)) = digits.parse().ok().and_then(|n| source.locate(n)) {
            return format!("{}{file}:{n}{}", &line[..idx], &rest[digits.len()..]);
        }
    }
    let indent: usize = line.len() - line.trim_start().len();
    let body = &line[indent..];
    let digits: String = body.chars().take_while(|c| c.is_ascii_digit()).collect();
    let after = &body[digits.len()..];
    if after.trim_start().starts_with(['│', '|'])
        && let Some((_, n)) = digits.parse().ok().and_then(|n| source.locate(n))
    {
        return format!("{}{n}{after}", &line[..indent]);
    }
    line.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str) -> ShaderSource {
        ShaderSource::concat(name, "p\np\n", |_| Ok(["x"; 10].join("\n"))).unwrap()
    }

    #[test]
    fn body_lines_are_counted_from_the_file() {
        let msg = "In create_shader_module, label = 'splat.wgsl'\n  ┌─ wgsl:19:13\n   │\n19 │     let x = foo;\n   │             ^^^ oops";
        let out = describe_error(msg, &[source("display.wgsl"), source("splat.wgsl")]);
        assert!(out.contains("splat.wgsl:7:13"), "{out}");
        assert!(out.contains("\n7 │     let x = foo;"), "{out}");
        assert!(out.contains("^^^ oops"));
    }

    #[test]
    fn shared_file_lines_name_the_file() {
        let at = |line: usize| {
            let msg = format!("label = 'display.wgsl'\n  ┌─ wgsl:{line}:3");
            describe_error(&msg, &[source("display.wgsl")])
        };
        assert!(at(3).contains("common.wgsl:1:3"));
        assert!(at(13).contains(&format!("{}:1:3", mix::SHADER)));
        assert!(at(23).contains("┌─ display.wgsl:1:3"));
        assert!(at(1).contains("┌─ wgsl:1:3"));
    }

    #[test]
    fn unknown_messages_pass_through() {
        let msg = "Shader validation error: something went wrong";
        assert_eq!(describe_error(msg, &[source("splat.wgsl")]), msg);
    }
}
