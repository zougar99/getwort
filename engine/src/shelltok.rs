//! Splits a user-configured command line into an argument vector *without a
//! shell*.
//!
//! SEC-11 (audit F-20): the engine must never hand a string to `sh -c` /
//! `cmd /C`. It tokenizes here, then execs the program with an argument vector,
//! and the shell grammar — expansion, redirection, chaining, here-docs — simply
//! does not exist. There is no variable expansion, no globbing, no command
//! substitution. What you type is what execs.
//!
//! The grammar is deliberately small (POSIX-flavoured):
//!
//! * whitespace separates arguments;
//! * `'single quotes'` — literal until the next single quote;
//! * `"double quotes"` — literal except that `\"`, `\\` and `\$` stand for
//!   `"`, `\` and `$`;
//! * `\x` outside quotes — `x` escapes the next character literally;
//! * everything else, `& | < > % ( ) ; $ ! * ?`, is an ordinary literal;
//! * an unbalanced quote or a trailing backslash is an error, never a guess.
//!
//! Empty input (or only whitespace) yields an empty vector, which callers treat
//! as "nothing configured".

/// Tokenize `input` into argv. Returns `Err` with a human-readable reason when
/// the line cannot be parsed; callers must refuse to execute in that case.
pub fn split_command_line(input: &str) -> Result<Vec<String>, String> {
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = input.chars();

    while let Some(ch) = chars.next() {
        match ch {
            c if c == ' ' || c == '\t' || c == '\n' || c == '\r' => {
                if in_token {
                    argv.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '\'' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => current.push(c),
                        None => return Err("unterminated single quote".to_string()),
                    }
                }
            }
            '"' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some('"') => current.push('"'),
                            Some('\\') => current.push('\\'),
                            Some('$') => current.push('$'),
                            Some(other) => {
                                // Unknown escape: keep both characters verbatim
                                // rather than inventing a meaning.
                                current.push('\\');
                                current.push(other);
                            }
                            None => return Err("unterminated escape in double quotes".to_string()),
                        },
                        Some(c) => current.push(c),
                        None => return Err("unterminated double quote".to_string()),
                    }
                }
            }
            '\\' => {
                in_token = true;
                match chars.next() {
                    Some(c) => current.push(c),
                    None => return Err("trailing backslash".to_string()),
                }
            }
            c => {
                in_token = true;
                current.push(c);
            }
        }
    }

    if in_token {
        argv.push(current);
    }
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::split_command_line;

    fn argv(input: &str) -> Vec<String> {
        split_command_line(input).expect("should parse")
    }

    #[test]
    fn whitespace_splits_arguments() {
        assert_eq!(argv("notify-send hello there"), ["notify-send", "hello", "there"]);
        assert_eq!(argv("  a\tb\nc  "), ["a", "b", "c"]);
    }

    #[test]
    fn empty_input_yields_no_argv() {
        assert_eq!(argv(""), Vec::<String>::new());
        assert_eq!(argv("   \t  "), Vec::<String>::new());
    }

    #[test]
    fn single_quotes_are_literal() {
        assert_eq!(
            argv("script.sh 'a $HOME `id` && b'"),
            ["script.sh", "a $HOME `id` && b"]
        );
    }

    #[test]
    fn double_quotes_handle_escapes() {
        assert_eq!(argv("echo \"a \\\"b\\\" \\\\ c\\x\""), ["echo", "a \"b\" \\ c\\x"]);
        assert_eq!(argv(r#"echo "costs \$5""#), ["echo", "costs $5"]);
    }

    #[test]
    fn double_quotes_keep_unknown_escapes_verbatim() {
        assert_eq!(argv(r#"echo "\n\q""#), ["echo", "\\n\\q"]);
    }

    #[test]
    fn backslash_escapes_next_character() {
        assert_eq!(argv(r"a\ b c"), ["a b", "c"]);
        assert_eq!(argv(r"\$HOME"), ["$HOME"]);
    }

    #[test]
    fn shell_metacharacters_are_ordinary_literals() {
        // None of these mean anything without a shell; that is the point.
        assert_eq!(
            argv("open http://x/?a=1&b=2 > /tmp/out; rm -rf /"),
            ["open", "http://x/?a=1&b=2", ">", "/tmp/out;", "rm", "-rf", "/"]
        );
    }

    #[test]
    fn unbalanced_quotes_are_an_error() {
        assert!(split_command_line("echo 'oops").is_err());
        assert!(split_command_line("echo \"oops").is_err());
        assert!(split_command_line("echo oops\\").is_err());
    }

    #[test]
    fn mixed_quoted_and_unquoted_parts_join() {
        assert_eq!(argv("pre'x y'post"), ["prex ypost"]);
        assert_eq!(argv(r#"say"hello world"now again"#), ["sayhello worldnow", "again"]);
    }
}
