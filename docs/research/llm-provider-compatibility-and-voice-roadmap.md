# Compatibilidade de provedores LLM e roadmap de voz do Chieko

> **Data da pesquisa:** 2026-12-09
> **Método:** inspeção da convenção de `docs/research` e leitura de documentação oficial, especificações
> e repositórios upstream. A pesquisa foi feita diretamente, sem SDK de terceiros como fonte de verdade.
> **Escopo:** contrato inicial agnóstico de provider para Rust, Gemini, OpenAI, Anthropic, NVIDIA NIM,
> xAI/Grok, OpenRouter, OpenCode, endpoints compatíveis com OpenAI, provider customizável e voz no
> macOS/iOS.

## Como ler

`☑️` é fato observado em uma fonte primária; `💭` é recomendação ou inferência de design para o Chieko.
`Nativo` significa que a API tem contrato próprio documentado. `OpenAI-adapter` significa que a
integração pode usar um adapter para o wire protocol OpenAI, mas não que todos os recursos ou modelos
sejam equivalentes. `Parcial` significa que a capacidade depende do modelo, endpoint, plano ou backend.
Links apontam diretamente para documentação oficial, especificação ou repositório upstream.

## 1. Resumo executivo

☑️ Há dois grupos que não devem ser confundidos:

1. **APIs nativas:** Gemini Interactions/Generate Content e Anthropic Messages têm modelos de mensagens,
   eventos e capacidades próprios.
2. **APIs no formato OpenAI:** OpenAI, xAI, NVIDIA NIM, OpenRouter e muitos servidores locais expõem
   variantes do protocolo Chat Completions e/ou Responses. A semelhança de JSON não garante paridade de
   semântica, schema, streaming, tool calling ou áudio.

💭 **Estágio inicial recomendado:** implementar primeiro o contrato interno e dois adapters: (a) OpenAI
   Responses/Chat Completions, que cobre OpenAI, xAI, NVIDIA NIM, OpenRouter e endpoints customizados; e
   (b) Gemini nativo. Em seguida adicionar Anthropic nativo. NIM, xAI e OpenRouter devem ter testes de
   compatibilidade próprios mesmo quando reutilizam o adapter OpenAI. Voz deve começar com Apple Speech
   + `AVSpeechSynthesizer`, com fallback local de STT/TTS; cloud voice é opt-in.

💭 **Decisão central:** o núcleo do agent não deve receber tipos de SDK de provider. Deve operar em
   mensagens, eventos, ferramentas, schemas, embeddings e áudio próprios; os adapters traduzem para o
   wire protocol e devolvem eventos normalizados, preservando o payload bruto redigido para diagnóstico.

## 2. Matriz de compatibilidade observada

| Provider / item | Endpoint/base URL e protocolo | Auth | Mensagens e streaming | Tools / structured output | Embeddings / áudio | Classificação e limitações |
|---|---|---|---|---|---|---|
| **Google Gemini** | Interactions REST: `https://generativelanguage.googleapis.com/v1beta/interactions`; Generate Content REST: `https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent`; Gemini também documenta Live API via WebSocket. [Interactions](https://ai.google.dev/gemini-api/docs/interactions), [API reference](https://ai.google.dev/api) | `x-goog-api-key`. [Getting started](https://ai.google.dev/gemini-api/docs/get-started) | Interactions usa `input`, `previous_interaction_id` e steps; streaming é SSE com `interaction.*`, `step.*` e `[DONE]`. Generate Content usa `contents[]` de `Content`/`Part`, com `streamGenerateContent` em SSE. [Streaming interactions](https://ai.google.dev/gemini-api/docs/streaming), [Generate content](https://ai.google.dev/gemini-api/docs/text-generation) | Nativo: client tools e server tools; function-call arguments podem chegar em deltas. Structured output/schema é documentado na geração e no Interactions. [Function calling](https://ai.google.dev/gemini-api/docs/function-calling), [Structured output](https://ai.google.dev/gemini-api/docs/structured-output) | `embedContent` gera embeddings. Live API oferece conversa bidirecional com áudio conforme modelo/configuração. [Embeddings](https://ai.google.dev/gemini-api/docs/embeddings), [Live API](https://ai.google.dev/gemini-api/docs/live) | **Nativo.** Não tratar como Chat Completions só porque há wrappers OpenAI; o envelope, histórico e eventos são diferentes. A documentação vigente chama Interactions de interface preferida e Generate Content de legado/suportada. |
| **OpenAI** | Base pública `https://api.openai.com/v1`; Responses em `POST /responses`, Chat Completions em `POST /chat/completions`, embeddings em `/embeddings`, áudio em `/audio/speech` e `/audio/transcriptions`. [Responses create](https://developers.openai.com/api/reference/resources/responses/methods/create), [Chat](https://developers.openai.com/api/reference/resources/chat), [Audio](https://developers.openai.com/api/docs/guides/audio) | API key em `Authorization: Bearer`; a documentação também cobre identidade de workload para cenários de produção. [Authentication](https://developers.openai.com/api/reference/authentication) | Responses usa `input`/items e eventos de streaming; Chat usa `messages[]`, JSON e SSE com `stream: true`. [Streaming](https://developers.openai.com/api/docs/guides/streaming), [Responses](https://developers.openai.com/api/reference/resources/responses) | Nativo: tools/function calling, MCP e Structured Outputs com `json_schema`; Chat usa `tools` e `response_format`, Responses usa `text.format`. [Function calling](https://developers.openai.com/api/docs/guides/function-calling), [Structured outputs](https://developers.openai.com/api/docs/guides/structured-outputs), [MCP](https://developers.openai.com/api/docs/guides/mcp) | Embeddings nativos; STT, TTS, live transcription e voice/realtime documentados. [Embeddings](https://developers.openai.com/api/reference/resources/embeddings/methods/create), [Audio reference](https://developers.openai.com/api/reference/resources/audio) | **Nativo e adapter de referência.** Responses deve ser o alvo novo; Chat Completions permanece útil para compatibilidade. Não assumir que todo endpoint compatível implementa Responses, MCP ou áudio. |
| **Anthropic Claude** | `https://api.anthropic.com/v1/messages` e `/v1/messages/count_tokens`; HTTPS JSON. [Messages](https://docs.anthropic.com/en/api/messages) | `x-api-key` e `anthropic-version`; headers adicionais dependem de feature/beta. [Authentication](https://docs.anthropic.com/en/api/getting-started) | `messages[]` com `role: user/assistant` e conteúdo em blocks (`text`, imagem, `tool_use`, `tool_result`); `system` é campo de topo. Streaming é SSE com eventos Messages. [Messages streaming](https://docs.anthropic.com/en/docs/build-with-claude/streaming) | Nativo: tools usam `input_schema`, `tool_use` e `tool_result`; structured output usa `output_config.format` com `type: json_schema`; strict tool use é separado. [Tool use](https://docs.anthropic.com/en/docs/build-with-claude/tool-use/overview), [Structured outputs](https://docs.anthropic.com/en/docs/build-with-claude/structured-outputs) | Anthropic declara que não oferece modelo próprio de embeddings e sugere provedores externos; não há contrato de áudio no Messages API equivalente a STT/TTS. [Embeddings](https://docs.anthropic.com/en/docs/build-with-claude/embeddings) | **Nativo; não é OpenAI-compatible.** Um adapter pode traduzir uma requisição interna, mas não se deve enviar `messages`/`tools` do wire OpenAI diretamente para `/v1/messages`. O system message, content blocks, ids, stop reasons e streaming têm semântica própria. |
| **NVIDIA NIM** | Hosted API: `https://integrate.api.nvidia.com/v1`; NIM self-hosted normalmente expõe `http://localhost:8000/v1` ou endpoint configurado. `POST /chat/completions`, `/responses` e `/embeddings` conforme versão/backend. [NIM API reference](https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html), [Architecture](https://docs.nvidia.com/nim/large-language-models/latest/reference/architecture.html) | Hosted: `Authorization: Bearer $NVIDIA_API_KEY`/chave do NVIDIA API Catalog. Self-hosted pode não exigir API key, mas ambiente privado pode exigir Bearer/mTLS. [NVIDIA auth](https://docs.nvidia.com/nemo/retriever/latest/extraction/api-keys/) | **OpenAI-adapter.** Chat messages seguem Chat Completions; streaming é SSE. Algumas versões expõem Responses e Anthropic-compatible `/messages`; isso é feature do NIM/backend, não uma propriedade universal. | Tool calling OpenAI-compatible, mas requer modelo/parser/backend compatível; structured output e Responses dependem de versão/modelo. NIM não conecta MCP diretamente: a aplicação converte ferramentas MCP para `tools`. [Tool calling/MCP](https://docs.nvidia.com/nim/large-language-models/advanced-use-cases/tool-calling-and-mcp) | `/embeddings` somente ao servir modelo de embedding; áudio não é capacidade geral do NIM LLM. VLM pode aceitar imagem conforme modelo. [API reference](https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html) | **OpenAI-adapter, parcial.** Self-hosted é atraente para privacidade/latência; hosted pode alterar disponibilidade/model IDs. Fixar modelo, versão, parser e capabilities em configuração/testes. |
| **xAI / Grok** | `https://api.x.ai/v1`; Responses preferido, Chat Completions legado/compatível; voice: `/v1/stt`, `/v1/tts`, `/v1/realtime`. [Overview](https://docs.grok.com/overview), [Text generation](https://docs.grok.com/developers/model-capabilities/text/generate-text) | `Authorization: Bearer $XAI_API_KEY`; realtime pode usar chave ou client secret efêmero. [Voice REST reference](https://docs.grok.com/developers/rest-api-reference/inference/voice) | Responses/Chat seguem formato próximo ao OpenAI; streaming de texto é SSE; STT streaming usa WebSocket. [Streaming](https://docs.grok.com/developers/model-capabilities/text/streaming), [STT](https://docs.grok.com/developers/model-capabilities/audio/speech-to-text) | Function calling e Structured Outputs; `text.format: json_schema` no Responses e tool args com schema estrito conforme docs. [Function calling](https://docs.grok.com/developers/tools/function-calling), [Structured outputs](https://docs.grok.com/developers/model-capabilities/text/structured-outputs) | Não há endpoint de embeddings apresentado na documentação consultada; há STT batch/streaming, TTS batch/streaming e speech-to-speech/realtime. [Voice overview](https://docs.grok.com/developers/model-capabilities/audio/voice) | **OpenAI-adapter para texto, nativo para voz.** Compatibilidade tem diferenças de eventos/capacidades; realtime lista eventos não suportados e nomes diferentes. [Grok realtime compatibility](https://docs.grok.com/developers/model-capabilities/audio/speech-to-speech) |
| **OpenRouter** | `https://openrouter.ai/api/v1`; Chat Completions em `/chat/completions`, Responses em `/responses`, embeddings em `/embeddings`, TTS em `/audio/speech`, STT em `/audio/transcriptions`. [API overview](https://openrouter.ai/docs/api_reference/overview) | Bearer API key; headers de atribuição como `HTTP-Referer`/`X-Title` são opcionais conforme documentação. [Authentication](https://openrouter.ai/docs/guides/overview/authentication) | Normaliza schemas próximos ao OpenAI; Chat usa `messages[]` e SSE com `stream`; Responses usa `input`. [Streaming](https://openrouter.ai/docs/guides/overview/streaming), [Responses](https://openrouter.ai/docs/api_reference/responses) | Tools são repassadas, mapeadas ou convertidas conforme o provider; structured output é condicionado aos modelos/provedores que suportam o parâmetro. [Tool calling](https://openrouter.ai/docs/guides/features/tool-calling), [Structured outputs](https://openrouter.ai/docs/guides/features/structured-outputs) | Embeddings e endpoints dedicados de STT/TTS existem; modelos/capacidades são variáveis por catálogo. [Embeddings](https://openrouter.ai/docs/guides/features/embeddings), [Speech-to-text](https://openrouter.ai/docs/api_reference/speech/transcriptions), [Text-to-speech](https://openrouter.ai/docs/api_reference/speech/speech) | **OpenAI-adapter, normalização com limitações.** É uma camada de roteamento de múltiplos providers; registrar modelo/provedor efetivo, fallback e policy de dados. |
| **OpenCode** | Não é um endpoint LLM único. É cliente/agent de coding com catálogo de providers/modelos; custom OpenAI-compatible usa `@opencode/ai/providers/openai-compatible` e `settings.baseURL`, por exemplo `http://127.0.0.1:1234/v1`. [Providers](https://opencode.ai/docs/providers), [Models/custom compatible](https://opencode.ai/docs/models), [source/docs](https://github.com/anomalyco/opencode/blob/dev/packages/web/src/content/docs/providers.mdx) | Credenciais são geridas pelo cliente/configuração (`/connect`, arquivo local ou referências `{env:...}`/`{file:...}`); Console pode guardar credenciais no gateway. [Config](https://opencode.ai/docs/config/), [Console providers](https://opencode.ai/docs/console/providers) | O app orquestra o agent; provider package escolhe wire API (OpenAI, Anthropic, Google, etc.). Compatível OpenAI é um adapter do cliente, não uma API “OpenCode Messages”. | Capabilities e limites podem ser informados por modelo; OpenCode alerta que valores custom são fallback e não são detectados automaticamente. [Models/capabilities](https://opencode.ai/docs/models) | Não é uma suíte de embeddings/áudio; usa capacidades do provider/package selecionado. | **Cliente + catálogo + adapters.** Não implementar “OpenCode provider” como se fosse um protocolo de modelo; integrar o endpoint/protocolo efetivo ou usar OpenCode como cliente separado. |
| **Outro endpoint OpenAI-compatible** | Base URL configurável + `/v1` ou prefixo documentado; contrato mínimo normalmente `/chat/completions` e opcionalmente `/embeddings`, `/responses`, `/audio/*`. | Header configurável, em geral Bearer; alguns usam API-key custom ou nenhum auth local. | Mensagens/streaming devem ser verificados por endpoint; SSE não implica os mesmos nomes de eventos. | Tools/JSON schema são opcionais e frequentemente model-specific. | Embeddings/áudio são opcionais; consultar `/models` não prova a capacidade. | **OpenAI-adapter com capability probing/testes.** Nunca habilitar capability somente por nome do provider. |
| **Provider customizável** | `base_url` HTTPS ou localhost explicitamente permitido; rota de chat, responses, embeddings, STT/TTS e headers configuráveis. | `Env`, keychain/secret store ou header referenciado; nunca segredo literal em Markdown/config commitada. | Adapter selecionável: `openai_chat`, `openai_responses`, `anthropic_messages`, `gemini`, `custom_http`. | Capabilities declaradas pelo usuário e confirmadas pelo wire/golden test; `unknown` é estado válido. | Endpoint/modality por capability, não por inferência do nome. | **Nativo do Chieko.** Deve ter allowlist de host/scheme, limites de timeout, redaction, SSRF protection e versão de configuração. |

## 3. Pontos de protocolo que exigem cuidado

### 3.1 Anthropic Messages não é OpenAI-compatible

☑️ Anthropic define `POST /v1/messages`, `system` no topo e conteúdo como blocks; uma chamada de tool
   retorna `tool_use` e a aplicação envia um `tool_result` em uma nova mensagem. [Messages API](https://docs.anthropic.com/en/api/messages), [tool round trip](https://docs.anthropic.com/en/docs/build-with-claude/tool-use/overview)

☑️ OpenAI Chat Completions define `messages[]` e tools como objetos `type: function` com `function`;
   OpenAI Responses usa `input`/items e eventos Responses. [Chat reference](https://developers.openai.com/api/reference/resources/chat), [Responses reference](https://developers.openai.com/api/reference/resources/responses)

☑️ Portanto, “Anthropic-compatible” pode significar um endpoint que aceita o wire Anthropic, enquanto
“OpenAI-compatible” significa outro contrato. Um proxy que diz suportar ambos pode expor rotas distintas,
transformar apenas um subconjunto ou aceitar os headers sem aplicar a semântica correspondente.

💭 O adapter interno deve ter funções de tradução separadas (`to_openai_chat`, `to_openai_responses`,
`to_anthropic_messages`, `to_gemini_interactions`). Não criar um `serde` universal que produza um JSON
ambíguo. Cada adapter deve declarar suas perdas: por exemplo, `developer` pode virar `system`, content
blocks de áudio podem não ter destino, ou uma ferramenta server-side pode não existir no provider.

### 3.2 O que OpenCode realmente representa

☑️ A documentação do OpenCode descreve um catálogo de providers/models, conexão de credenciais e
configuração de `baseURL`, headers, body, limites e capabilities; para outro runtime OpenAI-compatible,
ela pede o pacote `@opencode/ai/providers/openai-compatible` e modelos explicitamente configurados.
[Providers](https://opencode.ai/docs/providers), [custom model](https://opencode.ai/docs/models)

☑️ O repositório upstream explica que OpenCode usa AI SDK e Models.dev para suportar vários providers,
além de modelos locais. [Documentação upstream](https://github.com/anomalyco/opencode/blob/dev/packages/web/src/content/docs/providers.mdx)

💭 A classificação correta é: **OpenCode é um cliente/aplicação de agent e uma camada de configuração;
seus provider packages são adapters; seu Console pode funcionar como gateway para credenciais e modelos.**
Não é um protocolo LLM independente no mesmo nível de Anthropic Messages ou OpenAI Responses. Para o Chieko,
“OpenCode” entra como integração de cliente/gateway somente quando houver uma URL e wire contract
explicitamente escolhidos; o provider subjacente continua sendo OpenAI, Anthropic, Google ou custom.

## 4. Contrato agnóstico de provider para Rust

### 4.1 Modelo de domínio mínimo

💭 O núcleo pode ser dividido em tipos `serde` próprios, sem expor structs de SDK:

```text
ProviderId, ModelId, RequestId, ConversationId, ToolCallId

Message {
  role: System | Developer | User | Assistant | Tool,
  content: Vec<ContentPart>,
  name: Option<String>,
  tool_call_id: Option<ToolCallId>,
}

ContentPart = Text | Image { mime, bytes_or_uri } | Audio { mime, bytes_or_uri }
           | ToolCall { id, name, arguments_json }
           | ToolResult { id, content, is_error }

ToolDefinition { name, description, input_schema: serde_json::Value }
OutputFormat = Text | Json | JsonSchema { name, schema, strict }

LlmRequest {
  model, messages, tools, tool_choice, output_format,
  temperature/top_p/max_output_tokens, stream, metadata,
}

LlmEvent = Started | TextDelta | ReasoningDelta | ToolCallDelta
         | Usage | Completed | ProviderError
LlmResponse { output, tool_calls, finish_reason, usage, provider_request_id }
EmbeddingResponse { model, vectors, usage }
AudioChunk { mime, bytes, sequence, is_final }
```

💭 `ContentPart` deve aceitar bytes/URI, mas o adapter decide se o provider aceita base64, URL pública,
file id ou apenas texto. Campos desconhecidos devem ser preservados em `extra: Map<String, Value>` quando
isso não expuser segredo; isso reduz quebra diante de novos eventos.

### 4.2 Traits e adapters

💭 Uma fronteira assíncrona possível (assinaturas ilustrativas, não código a ser introduzido nesta pesquisa):

```rust
#[async_trait]
pub trait LlmProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn capabilities(&self, model: &ModelId) -> Capabilities;
    async fn complete(&self, request: LlmRequest) -> Result<LlmResponse, ProviderError>;
    async fn stream(&self, request: LlmRequest) -> Result<LlmEventStream, ProviderError>;
    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse, ProviderError>;
}

#[async_trait]
pub trait VoiceInput: Send {
    async fn start(&mut self, options: VoiceInputOptions) -> Result<VoiceInputStream, VoiceError>;
    async fn cancel(&mut self) -> Result<(), VoiceError>;
    async fn stop(&mut self) -> Result<(), VoiceError>;
}

#[async_trait]
pub trait VoiceOutput: Send {
    async fn speak(&mut self, text: &str, options: VoiceOutputOptions) -> Result<(), VoiceError>;
    async fn pause(&mut self) -> Result<(), VoiceError>;
    async fn resume(&mut self) -> Result<(), VoiceError>;
    async fn stop(&mut self) -> Result<(), VoiceError>;
}
```

💭 Os adapters iniciais seriam:

- `OpenAiWireAdapter`: OpenAI Responses/Chat; reutilizável por xAI, NIM, OpenRouter e custom somente
  quando a capability matrix e os golden tests confirmarem o wire.
- `GeminiAdapter`: Interactions primeiro; Generate Content/Live como capabilities separadas.
- `AnthropicAdapter`: Messages, content blocks, SSE events e tool loop próprios.
- `CustomHttpAdapter`: base URL, método/rota, auth e mapeamento declarados; não usar uma URL arbitrária
  como `OpenAiWireAdapter` sem opt-in explícito.
- `AppleVoiceAdapter`: ponte Swift/Objective-C para `Speech`, `AVAudioEngine` e `AVSpeechSynthesizer`.
- `LocalVoiceAdapter`: FFI/processo isolado para whisper.cpp/sherpa-onnx e TTS escolhido.

☑️ `reqwest::Client` oferece HTTP assíncrono, JSON, multipart, TLS e pooling; sua API assíncrona requer
Tokio. Tokio fornece runtime, tasks, timers, canais e `spawn_blocking` para trabalho CPU-bound. [reqwest](https://docs.rs/reqwest/latest/reqwest/), [Tokio](https://docs.rs/tokio/latest/tokio/)

💭 Portanto, a portabilidade Rust deve usar `reqwest` + Tokio para REST/SSE, um parser incremental de SSE
que não assuma o nome do evento e WebSocket somente em adapters que o requerem. Inferência local de áudio
deve rodar em worker/`spawn_blocking` ou processo separado para não bloquear o executor.

### 4.3 Capabilities

💭 Representar capacidades por modelo, não apenas por provider:

```text
text_input, image_input, audio_input
text_output, audio_output
stream_text, stream_reasoning, stream_tool_args
tool_calling, parallel_tools, strict_tool_schema
json_mode, json_schema_strict
embeddings, transcription, speech_synthesis, realtime_audio
server_tools, mcp_passthrough, stateful_conversations
```

Estados `supported`, `unsupported` e `unknown` são necessários. `unknown` bloqueia features destrutivas
ou de schema estrito até configuração/teste explícito. O `/models` de um endpoint pode informar nomes e
limites, mas não prova tool calling ou structured output; NIM e OpenCode documentam limitações dessa
descoberta. [NIM tools](https://docs.nvidia.com/nim/large-language-models/advanced-use-cases/tool-calling-and-mcp), [OpenCode capabilities](https://opencode.ai/docs/models)

### 4.4 Configuração e segredos

💭 A configuração versionada deve conter somente identificadores e referências:

```toml
[providers.openai]
protocol = "openai_responses"
base_url = "https://api.openai.com/v1"
api_key = { env = "OPENAI_API_KEY" }
models = ["<model-id>"]
capabilities = ["text_input", "text_output", "stream_text", "tool_calling", "json_schema_strict"]

[providers.local]
protocol = "openai_chat"
base_url = "http://127.0.0.1:1234/v1"
auth = "none"
```

- Aceitar HTTPS por padrão; permitir HTTP somente para loopback ou allowlist explícita.
- Validar scheme, host, porta e redirects para impedir SSRF e exfiltração por provider customizado.
- Resolver segredos de environment/keychain/secret manager no processo, nunca no frontend nem em logs.
- Redigir `Authorization`, `x-api-key`, `x-goog-api-key`, cookies, URLs assinadas e payloads de áudio.
- Separar chave de inferência, chave de modelo/download (por exemplo NGC) e credencial MCP.
- Aplicar limites de tamanho, tempo, concorrência, custo e volume de áudio antes de enviar dados.
- Não usar uma chave pessoal do usuário final no aplicativo distribuído; preferir broker/backend ou
  credencial local explicitamente controlada pelo usuário.

## 5. Retries, fallback e observabilidade

### 5.1 Política de retry/fallback

💭 Uma política inicial deve classificar erros:

- **Retryable:** timeout antes do primeiro byte, desconexão transitória, 408, 429 e 5xx; exponential
  backoff com jitter, limite por request e respeito a `Retry-After`.
- **Não retryable:** 400/schema inválido, 401/403, modelo inexistente, policy/privacy denial e tool
  arguments inválidos.
- **Fallback:** somente para um candidato permitido pela policy de privacidade, modalidade, custo e
  capability; registrar o motivo e o salto de provider.
- **Streaming:** depois de emitir texto ao usuário, não reiniciar silenciosamente em outro modelo; emitir
  erro/cancelamento ou retomar somente com protocolo que garanta continuidade.
- **Tools:** não repetir automaticamente uma chamada com efeito colateral sem idempotency key; uma falha
  depois do tool call precisa preservar `tool_call_id`, estado e resultado parcial.
- **Embeddings:** não trocar silenciosamente o modelo se a dimensão mudar; versionar `model`, dimensão,
  normalização e índice.

💭 O router deve ser o único dono do retry para evitar multiplicação de tentativas entre SDK, adapter e
agent loop. Fallback não deve mascarar falha de schema: o evento precisa registrar `error_class`,
`attempt`, `provider`, `model`, `wire_protocol` e `policy_version`.

### 5.2 Observabilidade sem vazamento

💭 Emitir spans/métricas com:

- `request_id`, `conversation_id` e correlation id MCP;
- provider/model/protocol e hash do endpoint (não a URL assinada completa);
- status HTTP/protocol error, retry count, fallback route, time-to-first-byte/token e duração total;
- tokens de entrada/saída/cache quando disponíveis, custo estimado e dimensão de embedding;
- contagem de tool calls, schema validation, cancelamentos e bytes de áudio;
- hash/redação do prompt e resposta para correlação opcional, sem conteúdo por padrão.

💭 OpenTelemetry é uma opção de exportação, mas o contrato deve continuar funcional sem collector. Nunca
gravar API key, áudio bruto, transcripts ou prompts no log padrão; uma captura de diagnóstico deve ser
opt-in, criptografada, com TTL e consentimento.

### 5.3 Wire tests e golden corpus

💭 Antes de habilitar um provider em produção, manter fixtures redigidas de:

1. request/response não-streaming de texto;
2. sequência completa de eventos SSE, incluindo `[DONE]`, erro e uso final;
3. tool call em uma e várias partes, execução e retorno de `tool_result`;
4. JSON mode e JSON Schema válido, recusado e truncado;
5. input multimodal e rejeição de MIME não suportado;
6. embeddings com dimensão esperada;
7. STT/TTS batch, streaming, cancelamento e formato de áudio quando aplicável;
8. headers/auth sem segredos nos snapshots;
9. timeout, 429, 5xx, disconnect e retry-after;
10. preservação de campos desconhecidos e ids de provider.

💭 O corpus deve ter uma camada de wire (payload exatamente enviado/recebido) e uma camada semântica
(`LlmEvent`/`LlmResponse`). Testar cada adapter contra o corpus e uma matriz provider × model × capability;
um provider só pode anunciar `strict_tool_schema`/`json_schema_strict` se o teste realmente validar o
schema. MCP deve ter testes de tradução `inputSchema` → tool schema e retorno de conteúdo.

## 6. MCP e ferramentas

☑️ MCP usa JSON-RPC e define `stdio` e Streamable HTTP como transportes padrão; em stdio, stdout deve
conter somente mensagens MCP válidas e logs devem ir para stderr. [MCP transports](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)

☑️ Um servidor MCP lista ferramentas com `name`, `description` e `inputSchema` JSON Schema, e o cliente
as invoca por `tools/call`; a especificação recomenda humano no loop para negar invocações. [MCP tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)

💭 O Chieko deve manter `McpTool` como tipo próprio e ter uma ponte explícita:

```text
MCP tools/list → ToolDefinition(input_schema)
Llm tool_call  → validação de nome/args → MCP tools/call
MCP result     → ToolResult(content, is_error) → mensagem do provider
```

Não enviar uma ferramenta MCP diretamente a um provider sem validar schema, allowlist, autorização e
confirmação de efeitos colaterais. NIM documenta que o cliente é quem conecta ao MCP e converte as
definições para o formato OpenAI; xAI/OpenAI podem oferecer MCP remoto, mas isso não torna todos os
providers equivalentes. [NIM MCP](https://docs.nvidia.com/nim/large-language-models/advanced-use-cases/tool-calling-and-mcp), [OpenAI MCP](https://developers.openai.com/api/docs/guides/mcp)

## 7. Roadmap de voz para conversar com o agent

### 7.1 Fatos de plataforma

☑️ Apple Speech fornece `SFSpeechRecognizer`, requests de áudio e `shouldReportPartialResults`; a
request pode exigir processamento on-device com `requiresOnDeviceRecognition`, mas isso só é honrado
quando `supportsOnDeviceRecognition` é verdadeiro. [Speech request](https://developer.apple.com/documentation/speech/sfspeechrecognitionrequest), [on-device support](https://developer.apple.com/documentation/Speech/SFSpeechRecognizer/supportsOnDeviceRecognition)

☑️ A Apple exige autorização de speech recognition e alerta que o processamento pode enviar áudio aos
servidores Apple; portanto “usar Speech” não é automaticamente “sem rede”. [Permission and data](https://developer.apple.com/documentation/speech/asking-permission-to-use-speech-recognition)

☑️ `SFSpeechRecognitionRequest.shouldReportPartialResults` entrega resultados intermediários, mas a
API não deve ser tratada como um detector de voz universal. VAD/endpointing, quando necessário, deve
ser implementado com captura de áudio e um componente de VAD, ou usado explicitamente no backend que o
documenta. [Partial results](https://developer.apple.com/documentation/speech/sfspeechrecognitionrequest/shouldreportpartialresults)

☑️ `AVSpeechSynthesizer` sintetiza `AVSpeechUtterance`, mantém fila, permite pause/continue/stop e
delegate de eventos. [AVSpeechSynthesizer](https://developer.apple.com/documentation/avfaudio/avspeechsynthesizer), [delegate](https://developer.apple.com/documentation/avfaudio/avspeechsynthesizerdelegate)

### 7.2 Fallbacks locais e licenças

☑️ `whisper.cpp` é um port C/C++ do Whisper, MIT, com exemplos de transcrição em tempo real, iOS e
macOS; `whisper-rs` fornece bindings Rust, mas o mirror GitHub está arquivado e aponta manutenção no
Codeberg. [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [whisper-rs status](https://github.com/tazz4843/whisper-rs), [whisper-rs current upstream](https://codeberg.org/tazz4843/whisper-rs)

☑️ `sherpa-onnx` é Apache-2.0, oferece STT/TTS/VAD offline, suporta macOS/iOS e Rust, entre outras
plataformas. [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)

☑️ O Piper original está arquivado e MIT; o desenvolvimento atual `OHF-Voice/piper1-gpl` licencia o
engine como GPL-3.0-or-later e não concede licença própria sobre os voice models. Cada voz exige leitura
de `MODEL_CARD` e da cadeia de datasets. [Piper original](https://github.com/rhasspy/piper), [Piper current](https://github.com/OHF-Voice/piper1-gpl), [Piper licensing](https://github.com/OHF-Voice/piper1-gpl/blob/main/docs/LICENSING.md)

💭 Para o primeiro release, preferir Apple TTS e `sherpa-onnx`/`whisper.cpp` local; usar Piper somente
depois de aprovar GPL e a licença específica da voz/modelo. A licença do engine não resolve a licença dos
pesos, dataset ou voz. Se a integração precisar de Rust puro, avaliar `whisper-rs` atual no Codeberg ou
FFI controlada para whisper.cpp; se precisar de TTS multiplataforma e VAD integrado, sherpa-onnx é o
candidato mais abrangente.

### 7.3 Interfaces e seleção

💭 `VoiceInput` deve produzir eventos sem acoplar Apple/cloud/local:

```text
VoiceInput.start(mode = PushToTalk | Manual, locale, privacy_policy)
  → Started { backend, on_device }
  → Partial { text, confidence?, timestamp }
  → Final { text, timestamp }
  → EndOfTurn | Cancelled | Error

VoiceInput.stop()   // finaliza a captura e solicita resultado final
VoiceInput.cancel() // descarta áudio/transcript parcial

VoiceOutput.speak(text, locale, voice, interrupt = false)
VoiceOutput.pause() / resume() / stop()
  → Started | WordBoundary? | Finished | Cancelled | Error
```

💭 Política de seleção no macOS/iOS:

1. **Apple Speech on-device**, se `supportsOnDeviceRecognition` e autorização estiverem disponíveis;
   rejeitar/avisar se a policy exigir zero rede e só houver modo Apple remoto.
2. **Local STT** (`sherpa-onnx` ou whisper.cpp) se on-device Apple não estiver disponível, falhar,
   estar indisponível no idioma ou o usuário preferir um backend controlado.
3. **Cloud STT** somente opt-in explícito e com indicador de destino; não usar como fallback silencioso.
4. TTS: **`AVSpeechSynthesizer`** primeiro no Apple platform; TTS local sherpa/Piper como fallback
   configurável. Cloud TTS só se o usuário habilitar.

💭 A camada Swift deve capturar microfone via `AVAudioEngine` e expor uma ponte IPC/FFI para o crate Rust;
o Rust coordena estado, cancelamento, transcript e agent loop. Não bloquear UI/audio thread com inferência.

### 7.4 Privacidade, latência e UX

💭 Requisitos de produto para a primeira versão:

- Push-to-talk por botão e atalho; gravar somente enquanto pressionado, sem wake word/always-on por padrão.
- Mostrar estado `ouvindo`, `processando`, `falando`, `cancelado` e backend selecionado.
- Cancelar TTS imediatamente em nova fala, tecla Escape ou ação do usuário; cancelar STT descarta o
  buffer não final e sinaliza o agent para não executar tool.
- Não persistir áudio bruto por padrão; transcript só entra na conversa após `Final` e confirmação da
  policy. Logs têm apenas métricas/redação.
- VAD local ou endpointing explícito para cortar silêncio; não confundir partial result da Apple com VAD.
- Metas de aceitação recomendadas (💭): primeiro partial em até 500 ms após fala estável; finalização
  de push-to-talk em até 1 s após release no perfil local; início de TTS em até 1,5 s após texto curto;
  cancelamento audível em até 150 ms; metas devem ser medidas por dispositivo/idioma e não tratadas como
  garantia de API.
- Indicador de microfone e permission flow testado em macOS/iOS; erro claro quando idioma/modelo local
  não estiver instalado.

### 7.5 Critérios de aceite de voz

💭 A primeira implementação é aceitável quando:

1. Sem rede, Apple on-device (quando disponível) e local fallback transcrevem uma frase de teste sem
   enviar bytes para host externo; o teste verifica logs/network mock.
2. Sem autorização, o app não inicia captura e orienta o usuário.
3. Push-to-talk produz `Partial` e `Final`, release encerra a utterance e cancel não cria mensagem.
4. Um segundo push-to-talk durante TTS cancela a fala sem deixar áudio sobreposto.
5. Apple TTS usa fila/delegate e `stop` limpa a fila; backend local reproduz o mesmo contrato de eventos.
6. Disconnect, modelo ausente, idioma não suportado, áudio corrompido e timeout geram erros tipados.
7. Fixtures de áudio e transcript são redigidas/licenciadas; modelos e voice models têm manifest de
   licença, versão, checksum e plataforma.
8. O agent só executa tool após transcript final e validação normal das permissões MCP; áudio não ganha
   atalho de autorização.

## 8. Sequência recomendada de implementação

### Estágio 0 — contrato e segurança

💭 Criar o contrato interno Rust, `Capabilities`, `ProviderConfig`, error taxonomy, secrets resolver,
redaction e golden corpus. Implementar mocks de `LlmProvider`, `VoiceInput` e `VoiceOutput` para testar
agent loop e MCP sem rede.

### Estágio 1 — texto e ferramentas de maior cobertura

💭 Entram:

1. OpenAI Responses + Chat fallback.
2. OpenAI-compatible adapter com xAI, OpenRouter e endpoint customizado explicitamente configurado.
3. Gemini Interactions nativo, com Generate Content como capability adicional.
4. Anthropic Messages nativo, incluindo content blocks, SSE e tool loop.
5. MCP tool bridge, validação de schema, confirmação humana e wire tests.
6. Retry/fallback policy, tracing, token/cost usage e provider health.

### Estágio 2 — inferência controlada e modalidade

💭 Adicionar NVIDIA NIM (hosted e self-hosted), com model/parser pinning e embeddings; habilitar xAI
STT/TTS/realtime e OpenRouter audio apenas por capability e opt-in. Adicionar embeddings OpenAI/Gemini,
índice versionado e teste de dimensão.

### Estágio 3 — voz local-first

💭 Implementar Apple Speech + `AVSpeechSynthesizer` como backend padrão do macOS/iOS, ponte Rust/Swift,
push-to-talk, cancelamento e métricas. Adicionar sherpa-onnx ou whisper.cpp para STT local e sherpa/Piper
com auditoria de licença para TTS. Só depois considerar cloud voice como fallback consentido.

### Estágio 4 — compatibilidade ampliada

💭 Adicionar Responses/Anthropic/Gemini variants de novos endpoints, modelos locais OpenAI-compatible,
OpenCode Console/gateway se o caso de uso justificar, e novos providers somente com ficha de capabilities,
wire fixtures, golden corpus e política de dados. A entrada de um provider não deve exigir mudança no
agent loop.

## 9. Limitações da pesquisa

- APIs, nomes de modelos, limites, preços, políticas de retenção, endpoints beta e capacidades podem mudar;
  a data desta pesquisa é 2026-12-09 e os links devem ser revalidados antes de implementação.
- “Compatível com OpenAI” foi tratado como compatibilidade de wire/protocolo, não como equivalência de
  qualidade, segurança, schema, eventos, contexto ou disponibilidade.
- A matriz não substitui teste contra cada model ID escolhido; capabilities podem variar dentro do mesmo
  provider e até entre backends da mesma imagem NIM.
- Apple Speech depende de OS, idioma, hardware, autorização e disponibilidade de on-device recognition;
  `shouldReportPartialResults` não é garantia de VAD ou endpointing.
- Licenças de pesos/vozes e dados de treinamento podem ser diferentes da licença do engine; Piper é o
  caso explícito que requer auditoria por voz.
- Metas de latência e a ordem Apple → local → cloud são recomendações/inferências para o Chieko, não
  garantias das fontes upstream.

