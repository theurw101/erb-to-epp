use regex_lite::Regex;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::process;
use wasm_bindgen::prelude::*;

// Extract all @-variables, excluding those in loops
fn extract_template_parameters(input: &str) -> Vec<String> {
    let tag_re = Regex::new(r"<%[\-=]?\s*([\s\S]*?)%>").unwrap();
    let var_re = Regex::new(r"@([a-zA-Z_]\w*)").unwrap();
    let pipe_re =
        Regex::new(r"each\s+(?:do\s+)?\|\s*([a-zA-Z_]\w*(?:\s*,\s*[a-zA-Z_]\w*)*)\s*\|").unwrap();

    let mut all_vars: HashSet<String> = HashSet::new();
    let mut pipe_vars: HashSet<String> = HashSet::new();

    //only scan in tags
    for tag_caps in tag_re.captures_iter(input) {
        let tag_content = &tag_caps[1];
        //find all @vars in this tag
        for var_caps in var_re.captures_iter(tag_content) {
            all_vars.insert(var_caps[1].to_string());
        }
        //find loop vars in this tag
        for pipe_caps in pipe_re.captures_iter(tag_content) {
            let pipe_list = &pipe_caps[1];
            for var in pipe_list.split(',') {
                pipe_vars.insert(var.trim().to_string());
            }
        }
    }

    //remove loop vars from all_vars
    all_vars.retain(|v| !pipe_vars.contains(v));

    //sort for deterministic output
    let mut vars: Vec<_> = all_vars.into_iter().collect();
    vars.sort();
    vars
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 || args.len() > 3 {
        eprintln!("Usage: {} <inputfile> [outputfile]", args[0]);
        process::exit(1);
    }

    let input_file = &args[1];

    //read input file
    let input_content = fs::read_to_string(input_file).unwrap_or_else(|_| {
        eprintln!("Error: Could not read file {}", input_file);
        process::exit(1);
    });

    //etract parameters and prompt user
    let mut params = extract_template_parameters(&input_content);

    if params.is_empty() {
        println!("No parameters found in {}.", input_file);
    } else {
        println!("Found following parameters in {}:", input_file);
        println!(
            "{}",
            params
                .iter()
                .map(|v| format!("@{}", v))
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!("Is this correct (if yes, press enter)? If not please specify which of these to eliminate (separated by commas if more than one):");
        print!("> ");
        io::stdout().flush().unwrap();

        let mut eliminate = String::new();
        io::stdin().read_line(&mut eliminate).unwrap();
        let eliminate = eliminate.trim();
        if !eliminate.is_empty() && eliminate.to_lowercase() != "done" {
            let to_remove: Vec<&str> = eliminate
                .split(',')
                .map(|x| x.trim().trim_start_matches('@'))
                .collect();
            params.retain(|v| !to_remove.contains(&v.as_str()));
        }

        println!("Done.");
        println!("Specify Datatypes of parameters for the tags (check your manifest or hiera, i.e. hash, string, boolean)");
        let mut param_types = Vec::new();
        for p in &params {
            print!("${}: ", p);
            io::stdout().flush().unwrap();
            let mut dtype = String::new();
            io::stdin().read_line(&mut dtype).unwrap();
            let dtype = dtype.trim();
            param_types.push((p.clone(), dtype.to_string()));
        }

        //convert code and prepend parameter tags
        let mut output_content = convert_code(&input_content);

        //build parameter tag block
        let tagblock = if param_types.len() == 1 {
            // Only one entry: everything on one line
            let (name, dtype) = &param_types[0];
            format!("<%- | {} ${} | -%>\n", capitalize_first(dtype), name)
        } else {
            //multiple entries: first on start line, each further entry on new line, closing on its own line
            let mut s = format!(
                "<%- | {} ${},",
                capitalize_first(&param_types[0].1),
                &param_types[0].0
            );
            for (name, dtype) in param_types.iter().skip(1) {
                s.push_str(&format!("\n      {} ${},", capitalize_first(dtype), name));
            }
            s.push_str("\n| -%>\n");
            s
        };
        output_content = format!("{}{}", tagblock, output_content);

        //helper function to capitalize first letter
        fn capitalize_first(s: &str) -> String {
            let mut c = s.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        }

        if args.len() == 3 {
            let output_file = &args[2];
            if let Err(e) = fs::write(output_file, output_content) {
                eprintln!("Error: Could not write to {}: {}", output_file, e);
                process::exit(1);
            }
        } else {
            println!("{}", output_content);
        }
        return;
    }

    //fallback: just convert if no parameters found
    let output_content = convert_code(&input_content);
    if args.len() == 3 {
        let output_file = &args[2];
        if let Err(e) = fs::write(output_file, output_content) {
            eprintln!("Error: Could not write to {}: {}", output_file, e);
            process::exit(1);
        }
    } else {
        println!("{}", output_content);
    }
}

// Strings and # comments are single tokens, so keywords and operators inside them are left alone
fn token_regex() -> Regex {
    Regex::new(r#"'[^'\n]*'|"[^"\n]*"|#[^\n%]*|[$@.:]?\w+|-?%>|&&|\|\||[!=][=~]|\s|."#).unwrap()
}

// Convert && and || of a condition to and/or.
// Ruby's and/or are weaker than &&/|| and equal to each other, puppet's `and` is stronger than `or`,
// so parens are added where the grouping would change.
// `||` that picks a value, like (@a || 'x') == 'y', is kept: puppet's `or` only returns true/false.
fn convert_and_or(tokens: &[&str]) -> String {
    fn wrap(out: &mut String, start: usize) {
        out.insert(out.trim_end().len(), ')');
        out.insert(start, '(');
    }
    let not_space = |t: &&&str| !t.trim().is_empty();
    let is_operator = |t: &str| matches!(t, "and" | "or" | "&&" | "||");
    let mut out = String::new();
    let mut operand_start = 0; //start of the current operand of a ruby and/or
    let mut operand_has_or = false; //it contains a converted ||
    let mut seen_keyword = false;
    let mut seen_or_keyword = false;
    let mut i = 0;
    while i < tokens.len() {
        let prev = tokens[..i].iter().rev().find(not_space).copied();
        let next = tokens[i + 1..].iter().find(not_space).copied();
        match tokens[i] {
            "(" | "[" | "{" => {
                let mut depth = 0;
                let len = tokens[i..].iter().position(|t| {
                    match *t {
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                });
                let end = len.map_or(tokens.len() - 1, |l| i + l);
                let after = tokens[end + 1..].iter().find(not_space).copied();
                //parens that are only tested for true/false, not compared or passed to a function
                if tokens[i] == "("
                    && len.is_some()
                    && prev.map_or(true, |t| t == "!" || is_operator(t))
                    && after.map_or(true, is_operator)
                {
                    out.push_str(&format!("({})", convert_and_or(&tokens[i + 1..end])));
                } else {
                    out.push_str(&tokens[i..=end].concat());
                }
                i = end;
            }
            "&&" | "||" => {
                //a literal on the right is a default value
                let default_value = next.map_or(false, |t| {
                    t == "nil" || t.starts_with(|c: char| "'\"[{".contains(c) || c.is_ascii_digit())
                });
                if tokens[i] == "||" && default_value {
                    out.push_str("||");
                } else {
                    if !out.ends_with(char::is_whitespace) {
                        out.push(' ');
                    }
                    out.push_str(if tokens[i] == "&&" { "and" } else { "or" });
                    if tokens.get(i + 1).map_or(false, |t| !t.trim().is_empty()) {
                        out.push(' ');
                    }
                    operand_has_or |= tokens[i] == "||";
                }
            }
            keyword @ ("and" | "or") => {
                if operand_has_or {
                    wrap(&mut out, operand_start);
                }
                if keyword == "and" && seen_or_keyword {
                    wrap(&mut out, 0);
                    seen_or_keyword = false;
                }
                seen_keyword = true;
                seen_or_keyword |= keyword == "or";
                out.push_str(keyword);
                out.push(' ');
                operand_start = out.len();
                operand_has_or = false;
                while tokens.get(i + 1).map_or(false, |t| t.trim().is_empty()) {
                    i += 1;
                }
            }
            token => out.push_str(token),
        }
        i += 1;
    }
    if operand_has_or && seen_keyword {
        wrap(&mut out, operand_start);
    }
    out
}

// Convert ruby's low-precedence `not expr` to `!(expr)`; the operand ends at and/or, `{`, a closing bracket, newline or tag end
fn convert_not(tag: &str) -> String {
    let token_re = token_regex();
    let mut out = String::new();
    let mut depth = 0;
    let mut open_nots: Vec<i32> = Vec::new(); //bracket depth of each unclosed !(
    let mut skip_space = false;
    for token in token_re.find_iter(tag).map(|m| m.as_str()) {
        if skip_space && (token == " " || token == "\t") {
            continue;
        }
        skip_space = false;
        if matches!(token, "and" | "or" | "{" | ")" | "]" | "}" | "\n" | "%>" | "-%>") {
            while open_nots.last() == Some(&depth) {
                open_nots.pop();
                out.insert(out.trim_end().len(), ')');
            }
        }
        match token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            _ => {}
        }
        if token == "not" {
            out.push_str("!(");
            open_nots.push(depth);
            skip_space = true;
        } else {
            out.push_str(token);
        }
    }
    out
}

fn convert_code(input: &str) -> String {
    //regex patterns
    let tag_re = Regex::new(r"(?s)<%[\-=]?\s*.*?%>").unwrap(); //tags, may span lines
    let var_re = Regex::new(r"@([a-zA-Z_]\w*)").unwrap(); //variables
    let if_re =
        Regex::new(r"<%(?P<open_dash>-?)\s*if\s+(?P<cond>.*?)\s*(?P<close_dash>-?)%>").unwrap(); //if
    let unless_re =
        Regex::new(r"<%(?P<open_dash>-?)\s*unless\s+(?P<cond>.*?)\s*(?P<close_dash>-?)%>").unwrap(); //if
    let end_re = Regex::new(r"<%(?P<open_dash>-?)\s*end\s*(?P<close_dash>-?)%>").unwrap(); //end
    let elsif_re =
        Regex::new(r"<%(?P<open_dash>-?)\s*elsif\s+(?P<cond>.*?)\s*(?P<close_dash>-?)%>").unwrap(); //elsif
    let else_re = Regex::new(r"<%(?P<open_dash>-?)\s*else\s*(?P<close_dash>-?)%>").unwrap(); //else
    let each_re_1= Regex::new(r"<%(?P<open_dash>-?)\s*\s+(?P<cond>.*?)\.each\s+do\s+\|\s*(?P<each_args>.*?)\s*\|\s*(?P<close_dash>-?)%>").unwrap(); //each
    let each_args_re = Regex::new(r"\|\s*([a-zA-Z_]\w*(?:\s*,\s*[a-zA-Z_]\w*)*)\s*\|").unwrap(); //each_args
    let var_no_dollar_re =
        Regex::new(r"<%=\s*(?P<expr>\w+(?:\[[^\]]+\]|\.\w+)*)\s*(?P<close_dash>-?)%>").unwrap(); //vars without $
    let each_re_2 = Regex::new(r"<%(?P<open_dash>-?)\s*\(\s*(?P<cond>\$[^\)]+?)\s*\|\|\s*\{\}\s*\)\.each\s+\|\s*(?P<each_args>[^|]+?)\s*\|\s*\{\s*(?P<close_dash>-?)%>").unwrap(); //second each iteration
    let block_re = Regex::new(r#"'[^'\n]*'|"[^"\n]*"|#[^\n%]*|\bdo\b|[{}]"#).unwrap(); //block start/end; strings and comments match first so they are skipped
    let scope_fn_re = Regex::new(r"\bscope\.function_").unwrap(); //scope.function_
    //statements on their own line inside a multiline tag; pre/post keep a <% or %> sharing the line
    let ml = |stmt: &str| {
        Regex::new(&format!(r"(?m)^(?P<pre>[ \t]*(?:<%-?)?[ \t]*){stmt}(?P<post>[ \t]*-?%>)?[ \t]*$")).unwrap()
    };
    let ml_if_re = ml(r"if[ \t]+(?P<cond>.+?)");
    let ml_unless_re = ml(r"unless[ \t]+(?P<cond>.+?)");
    let ml_elsif_re = ml(r"elsif[ \t]+(?P<cond>.+?)");
    let ml_else_re = ml("else");
    let ml_end_re = ml("end");
    let ml_each_re = ml(r"(?P<cond>.+?)\.each[ \t]+do[ \t]*\|(?P<each_args>[^|]*)\|");
    let versioncmp_brackets_re = Regex::new(r"(versioncmp\s*\()\s*\[\s*(.*?)\s*\]\s*(\))").unwrap(); //square bracket insode versioncmp
    //$var.is_a?(Type), only for types that have the same name in ruby and puppet
    let is_a_re = Regex::new(r"(?P<open>\()?(?P<expr>\$\w+(?:\[(?:[^\[\]]|\[[^\[\]]*\])*\]|\.\w+)*)\.is_a\?(?:\(\s*(?P<t1>Hash|Array|String|Integer|Float|Numeric)\s*\)|[ \t]+(?P<t2>Hash|Array|String|Integer|Float|Numeric)\b)(?P<close>\))?").unwrap();

    let token_re = token_regex();
    //converted if/unless/elsif, alone in a tag or on a line of a multiline tag
    let condition_re = Regex::new(r"(?m)^(?P<pre>\s*(?:<%-?)?\s*(?:\}\s*)?(?:if|unless|elsif)\s+)(?P<cond>.+?)(?P<post>\s*\{\s*(?:-?%>)?\s*)$").unwrap();

    //block params (do |a, b| or { |a, b|) used bare in later code need a $ too
    let block_params_re = Regex::new(r"(?:\bdo|\{)\s*\|\s*([a-zA-Z_]\w*(?:\s*,\s*[a-zA-Z_]\w*)*)\s*\|").unwrap();
    let mut block_params: Vec<String> = block_params_re
        .captures_iter(input)
        .flat_map(|c| c[1].split(',').map(|v| v.trim().to_string()).collect::<Vec<_>>())
        .collect();
    block_params.sort();
    block_params.dedup();
    //shortcut: a block param name is $-prefixed in every tag of the template, also inside "strings"; track block scope if that bites
    let bare_param_re = (!block_params.is_empty()).then(|| {
        Regex::new(&format!(
            r"(?P<pre>[$@.:'\w]?)\b(?P<name>{})\b(?P<post>[(:'\w]?)",
            block_params.join("|")
        ))
        .unwrap()
    });

    //process tags
    let mut result = input.to_string();
    let mut blocks: Vec<bool> = Vec::new(); //open blocks, true = loop wrapped in an extra if
    result = tag_re
        .replace_all(&result, |caps: &regex_lite::Captures| {
            let mut tag = caps[0].to_string();
            // Replace all @var with $var
            tag = var_re
                .replace_all(&tag, |c: &regex_lite::Captures| format!("${}", &c[1]))
                .to_string();
            if tag.contains('\n') {
                //multiline tag: convert each statement line
                tag = ml_if_re.replace_all(&tag, "${pre}if $cond {$post").to_string();
                tag = ml_unless_re.replace_all(&tag, "${pre}unless $cond {$post").to_string();
                tag = ml_elsif_re.replace_all(&tag, "${pre}} elsif $cond {$post").to_string();
                tag = ml_else_re.replace_all(&tag, "${pre}} else {$post").to_string();
                tag = ml_end_re.replace_all(&tag, "${pre}}$post").to_string();
                tag = ml_each_re.replace_all(&tag, "${pre}$cond.each |$each_args| {$post").to_string();
            } else {
                //convert <% if ... %> to <% if ... { %>
                tag = if_re
                    .replace_all(&tag, "<%$open_dash if $cond { $close_dash%>")
                    .to_string();
                //convert <% unless ... %> to <% unless ... { %>
                tag = unless_re
                    .replace_all(&tag, "<%$open_dash unless $cond { $close_dash%>")
                    .to_string();
                //convert <% end %> to <% } %>
                tag = end_re
                    .replace_all(&tag, "<%$open_dash } $close_dash%>")
                    .to_string();
                //convert <% elsif ... %> to <% } elsif { %>
                tag = elsif_re
                    .replace_all(&tag, "<%$open_dash } elsif $cond { $close_dash%>")
                    .to_string();
                //convert <% else %> to <% } else { %>
                tag = else_re
                    .replace_all(&tag, "<%$open_dash } else { $close_dash%>")
                    .to_string();
                //convert <% ....each do | f,g,... | %> to <% ....each | f,g,... | { %>
                tag = each_re_1
                    .replace_all(
                        &tag,
                        "<%$open_dash $cond.each | $each_args | { $close_dash%>",
                    )
                    .to_string();
            }
            //convert | f,g,... | to | $f,$g,... | in loops
            tag = each_args_re
                .replace_all(&tag, |caps: &regex_lite::Captures| {
                    let vars = &caps[1];
                    let replaced: Vec<String> =
                        vars.split(',').map(|v| format!("${}", v.trim())).collect();
                    format!("| {} |", replaced.join(", "))
                })
                .to_string();
            //add $ to bare block params, skipping $x @x .x :x 'x' x( x: x'
            if let Some(re) = &bare_param_re {
                tag = re
                    .replace_all(&tag, |c: &regex_lite::Captures| {
                        if c["pre"].is_empty() && c["post"].is_empty() {
                            format!("${}", &c["name"])
                        } else {
                            c[0].to_string()
                        }
                    })
                    .to_string();
            }
            if !tag.starts_with("<%#") {
                tag = convert_not(&tag);
            }
            //convert $x.is_a?(Hash) to ($x =~ Hash), reusing parens that already surround it
            tag = is_a_re
                .replace_all(&tag, |c: &regex_lite::Captures| {
                    let data_type = c.name("t1").or(c.name("t2")).map_or("", |m| m.as_str());
                    let (open, close) = match (c.name("open"), c.name("close")) {
                        (Some(_), None) => ("((", ")"),
                        (None, Some(_)) => ("(", "))"),
                        _ => ("(", ")"),
                    };
                    format!("{}{} =~ {}{}", open, &c["expr"], data_type, close)
                })
                .to_string();
            tag = condition_re
                .replace_all(&tag, |c: &regex_lite::Captures| {
                    let tokens: Vec<&str> =
                        token_re.find_iter(c.name("cond").unwrap().as_str()).map(|m| m.as_str()).collect();
                    format!("{}{}{}", &c["pre"], convert_and_or(&tokens), &c["post"])
                })
                .to_string();
            // add missing $ inside tags
            tag = var_no_dollar_re
                .replace_all(&tag, |caps: &regex_lite::Captures| {
                    let expr = &caps["expr"];
                    //let var = &caps[1];
                    let close_dash = caps.name("close_dash").map_or("", |m| m.as_str());
                    let root_var = expr.split(['[', '.']).next().unwrap_or("");
                    if root_var.starts_with('$') {
                        caps[0].to_string()
                    } else {
                        let rewritten_expr = expr.replacen(root_var, &format!("${}", root_var), 1);
                        format!("<%= {} {}%>", rewritten_expr, close_dash)
                    }
                })
                .to_string();
            //close the extra if together with the loop it wraps
            tag = block_re
                .replace_all(&tag, |caps: &regex_lite::Captures| {
                    match &caps[0] {
                        "{" | "do" => blocks.push(false),
                        "}" if blocks.pop() == Some(true) => return "} }".to_string(),
                        _ => {}
                    }
                    caps[0].to_string()
                })
                .to_string();
            // add if to before each fn
            tag = each_re_2
                .replace_all(&tag, |caps: &regex_lite::Captures| {
                    if let Some(wrapped) = blocks.last_mut() {
                        *wrapped = true;
                    }
                    let open_dash = caps.name("open_dash").map_or("", |m| m.as_str());
                    let close_dash = caps.name("close_dash").map_or("", |m| m.as_str());
                    let cond = &caps["cond"];
                    let each_args = &caps["each_args"];
                    //check each quoted key like ['a']["b"] before it is accessed: 'key' in previous_path
                    //variable keys and array indexes get no check, `in` would look for the index among the array values
                    let key_re = Regex::new(r"\[(?:[^\[\]]|\[[^\[\]]*\])*\]").unwrap();
                    let mut checks = Vec::new();
                    for m in key_re.find_iter(cond) {
                        let key = m.as_str()[1..m.as_str().len() - 1].trim();
                        if key.starts_with(['\'', '"']) {
                            checks.push(format!("({} in {})", key, &cond[..m.start()]));
                        }
                    }
                    //Collection is Array or Hash
                    checks.push(format!("({} =~ Collection)", cond));
                    //join if by "and"
                    let condition = checks.join(" and ");
                    format!(
                        "<%- if {} {{ -%>\n<%{} {}.each | {} | {{ {}%>",
                        condition,
                        open_dash,
                        cond,
                        each_args.trim(),
                        close_dash
                    )
                })
                .to_string();
            //remove scope.function_
            tag = scope_fn_re.replace_all(&tag, "").to_string();
            //remove square brackets inside versioncmp
            tag = versioncmp_brackets_re
                .replace_all(&tag, "$1$2$3")
                .to_string();
            tag //output tag
        })
        .to_string();
    result
}

// wasm
#[wasm_bindgen]
pub fn convert_erb_to_epp(erb_input: &str) -> String {
    // Optional: Helps display Rust panics safely in the browser console
    #[cfg(feature = "console_error_panic_hook")]
    console_error_panic_hook::set_once();

    // Call your internal engine and return the resulting String straight to JS
    convert_code(erb_input)
}