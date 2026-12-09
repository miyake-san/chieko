//! Consulta FTS5 segura (KB-1): a entrada do usuário nunca é interpretada como sintaxe FTS.

/// Como interpretar o texto da busca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchMode {
    /// Cada palavra vira um termo entre aspas (AND implícito). Seguro com qualquer entrada.
    #[default]
    Safe,
    /// Sintaxe FTS5 crua (`AND`, `OR`, `NEAR`, prefixo `*`). Pode falhar com entrada inválida.
    Raw,
}

/// Converte `input` numa expressão `MATCH`. `None` se não sobra nenhum termo (busca vazia).
///
/// Em `Safe`: `foo-bar` → `"foo-bar"`, `C++` → `"C++"`, `AND` → `"AND"` (vira palavra comum),
/// aspas internas são descartadas.
#[must_use]
pub fn match_expression(input: &str, mode: SearchMode) -> Option<String> {
    match mode {
        SearchMode::Raw => {
            let trimmed = input.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        SearchMode::Safe => {
            let terms: Vec<String> = input
                .split_whitespace()
                .map(|word| word.replace('"', ""))
                .filter(|word| !word.is_empty())
                .map(|word| format!("\"{word}\""))
                .collect();
            (!terms.is_empty()).then(|| terms.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn quotes_each_word() {
        assert_eq!(
            match_expression("foo bar", SearchMode::Safe).as_deref(),
            Some("\"foo\" \"bar\"")
        );
        assert_eq!(
            match_expression("  a\"b  ", SearchMode::Safe).as_deref(),
            Some("\"ab\"")
        );
        assert_eq!(match_expression("   ", SearchMode::Safe), None);
        assert_eq!(match_expression("\"\"", SearchMode::Safe), None);
        assert_eq!(
            match_expression(" a OR b ", SearchMode::Raw).as_deref(),
            Some("a OR b")
        );
    }

    #[test]
    fn hostile_inputs_never_raise_a_syntax_error() {
        let conn = Connection::open_in_memory().unwrap();
        crate::schema::migrate(&conn).unwrap();
        conn.execute("INSERT INTO knowledge_fts(id,title,content,summary) VALUES ('1','C++ guia','foo-bar e AND','')", []).unwrap();

        let hostile = [
            "foo-bar", "C++", "\"abc", "AND", "OR NOT", "a*", "(", ")", "NEAR(", "x:y", "^", "-",
            "'", "%", "ü", "知恵",
        ];
        for input in hostile {
            let Some(expr) = match_expression(input, SearchMode::Safe) else {
                continue;
            };
            let res: rusqlite::Result<Vec<String>> = conn
                .prepare("SELECT id FROM knowledge_fts WHERE knowledge_fts MATCH ?1 ORDER BY rank LIMIT 10")
                .and_then(|mut s| s.query_map([&expr], |r| r.get(0)).and_then(Iterator::collect));
            assert!(res.is_ok(), "{input:?} → {expr:?} falhou: {res:?}");
        }
    }

    #[test]
    fn raw_mode_can_still_fail_by_design() {
        let conn = Connection::open_in_memory().unwrap();
        crate::schema::migrate(&conn).unwrap();
        let bad = conn
            .prepare("SELECT id FROM knowledge_fts WHERE knowledge_fts MATCH ?1")
            .and_then(|mut s| {
                s.query_map(["foo-bar"], |r| r.get::<_, String>(0))
                    .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
            });
        assert!(bad.is_err(), "sanity: `foo-bar` cru é erro de sintaxe FTS5");
    }
}
