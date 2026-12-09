//! Parser SSE incremental. Não assume nomes de evento: entrega `event` (se houver) e `data`.

use crate::error::ProviderError;

/// Evento SSE despachado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// Campo `event:` (None quando ausente — comum em APIs que usam só `data:`).
    pub event: Option<String>,
    /// Linhas `data:` unidas por `\n`.
    pub data: String,
    /// Campo `id:`, se houver.
    pub id: Option<String>,
}

/// Decodificador SSE alimentado por pedaços de bytes de qualquer tamanho.
#[derive(Debug)]
pub struct SseParser {
    line: Vec<u8>,
    first_line: bool,
    skip_lf: bool,
    event: Option<String>,
    id: Option<String>,
    data: Vec<String>,
    pending_bytes: usize,
    max_event_bytes: usize,
}

impl Default for SseParser {
    fn default() -> Self {
        Self::new()
    }
}

impl SseParser {
    /// Limite padrão por evento: 4 MiB.
    pub const DEFAULT_MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;

    /// Parser com limite padrão.
    pub fn new() -> Self {
        Self::with_limit(Self::DEFAULT_MAX_EVENT_BYTES)
    }

    /// Parser com teto de bytes por evento (protege contra servidor que nunca fecha o evento).
    pub fn with_limit(max_event_bytes: usize) -> Self {
        Self {
            line: Vec::new(),
            first_line: true,
            skip_lf: false,
            event: None,
            id: None,
            data: Vec::new(),
            pending_bytes: 0,
            max_event_bytes,
        }
    }

    /// Consome um pedaço e devolve os eventos completos que ele fechou. Aceita `\n`, `\r\n` e `\r`.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>, ProviderError> {
        let mut out = Vec::new();
        for &b in chunk {
            if self.skip_lf {
                self.skip_lf = false;
                if b == b'\n' {
                    continue;
                }
            }
            match b {
                b'\n' => self.end_line(&mut out),
                b'\r' => {
                    self.end_line(&mut out);
                    self.skip_lf = true;
                }
                _ => {
                    self.line.push(b);
                    self.pending_bytes += 1;
                    if self.pending_bytes > self.max_event_bytes {
                        return Err(ProviderError::Protocol(
                            "evento SSE excede o limite de tamanho".into(),
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Fim do corpo. Pela especificação um evento sem linha em branco final é descartado; aqui, de forma
    /// leniente, um evento com `data` pendente é entregue (alguns servidores fecham sem a linha vazia).
    pub fn finish(&mut self) -> Option<SseEvent> {
        let mut out = Vec::new();
        if !self.line.is_empty() {
            self.end_line(&mut out);
        }
        self.dispatch(&mut out);
        out.pop()
    }

    fn end_line(&mut self, out: &mut Vec<SseEvent>) {
        let raw = std::mem::take(&mut self.line);
        let mut line = String::from_utf8_lossy(&raw).into_owned();
        if self.first_line {
            self.first_line = false;
            if let Some(rest) = line.strip_prefix('\u{feff}') {
                line = rest.to_owned();
            }
        }
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line.as_str(), ""),
        };
        match field {
            "data" => self.data.push(value.to_owned()),
            "event" => self.event = Some(value.to_owned()),
            "id" if !value.contains('\0') => self.id = Some(value.to_owned()),
            _ => {}
        }
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        self.pending_bytes = 0;
        let event = self.event.take();
        let id = self.id.take();
        if self.data.is_empty() {
            return;
        }
        let data = std::mem::take(&mut self.data).join("\n");
        out.push(SseEvent { event, data, id });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(chunks: &[&[u8]]) -> Vec<SseEvent> {
        let mut p = SseParser::new();
        let mut out = Vec::new();
        for c in chunks {
            out.extend(p.feed(c).unwrap());
        }
        out.extend(p.finish());
        out
    }

    #[test]
    fn basic_event_without_name() {
        let ev = all(&[b"data: {\"a\":1}\n\n"]);
        assert_eq!(
            ev,
            vec![SseEvent {
                event: None,
                data: "{\"a\":1}".into(),
                id: None
            }]
        );
    }

    #[test]
    fn split_at_every_byte_gives_same_result() {
        let src = b"event: step.delta\r\ndata: one\r\ndata: two\r\n\r\n: comment\ndata: [DONE]\n\n";
        let whole = all(&[src]);
        let bytes: Vec<&[u8]> = src.chunks(1).collect();
        assert_eq!(all(&bytes), whole);
        assert_eq!(whole.len(), 2);
        assert_eq!(whole[0].event.as_deref(), Some("step.delta"));
        assert_eq!(whole[0].data, "one\ntwo");
        assert_eq!(whole[1].data, "[DONE]");
    }

    #[test]
    fn cr_only_and_crlf_split_across_chunks() {
        let ev = all(&[b"data: a\r", b"\n\r", b"\ndata: b\r\r"]);
        assert_eq!(
            ev.iter().map(|e| e.data.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn multibyte_utf8_split_inside_character() {
        let s = "data: olá ✓\n\n".as_bytes();
        let (a, b) = s.split_at(s.len() - 6);
        let ev = all(&[a, b]);
        assert_eq!(ev[0].data, "olá ✓");
    }

    #[test]
    fn bom_comments_unknown_fields_and_empty_data() {
        let ev = all(&[b"\xef\xbb\xbfevent: x\n\nretry: 5\nfoo: bar\ndata\n\ndata: z\n\n"]);
        // evento sem data é ignorado; "data" sem ':' conta como data vazia
        assert_eq!(
            ev.iter().map(|e| e.data.as_str()).collect::<Vec<_>>(),
            ["", "z"]
        );
    }

    #[test]
    fn unterminated_event_is_delivered_on_finish() {
        let ev = all(&[b"data: tail"]);
        assert_eq!(ev[0].data, "tail");
    }

    #[test]
    fn oversized_event_errors() {
        let mut p = SseParser::with_limit(8);
        assert!(p.feed(b"data: 0123456789").is_err());
    }
}
