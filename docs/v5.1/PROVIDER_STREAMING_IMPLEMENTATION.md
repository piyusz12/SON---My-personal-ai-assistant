# SON V5.1 Provider Streaming & End-to-End Cancellation (`PROVIDER_STREAMING_IMPLEMENTATION.md`)

**Milestone:** SON V5.1 Phase 1  
**Status:** Implemented & Verified (Unit + Mock HTTP Tier B + Windows Named Pipe E2E + WPF UI Tests)

---

## 1. Architecture Overview

In SON V5.0, `OpenAiCompatibleAdapter::stream`, `AnthropicAdapter::stream`, and `GeminiAdapter::stream` blocked on `generate()` and returned a single `StreamDelta { done: true }`, while `ChatViewModel` waited on a synchronous `chat_send` RPC.

In **SON V5.1**, streaming operates incrementally end-to-end across all four layers:

1. **Chunk-Resilient SSE Parser (`crates/son-providers/src/sse.rs`):**
   - `SseParser::feed_bytes` + `SseParser::finish` decodes arbitrary TCP byte splits, preserves split multi-byte UTF-8 sequences without corruption, handles `\r\n` / `\n` / `\r`, ignores `: comment` keep-alives, concatenates multi-line `data:` blocks, and tracks `event:` / `id:` / `retry:` metadata.
2. **Normalized Streaming Model (`crates/son-providers/src/types.rs`):**
   - `StreamEvent`: `Start`, `TextDelta`, `ToolCallStart`, `ToolCallDelta`, `ToolCallComplete`, `Usage`, `FinishReason`, `Error`, and `Done`.
   - `AIProvider::stream_events` implemented across `OpenAiCompatibleAdapter`, `AnthropicAdapter`, `GeminiAdapter`, and `OllamaProviderAdapter`; legacy `AIProvider::stream` delegates cleanly to `stream_events` via `collect_stream_deltas`.
3. **Router Governance (`crates/son-providers/src/router.rs`):**
   - `ProviderRouter::stream_execute` enforces `LocalOnly` network boundaries, `PrivacySettings`, `CloudPrivacyPreview` confirmation gates, PII redaction, per-provider budgets, and circuit breakers before opening a stream, and only allows explicit fallback if **zero** output (`TextDelta` or `ToolCallStart`) has been emitted.
4. **Orchestrator, Cancellation Registry & Named Pipe Streaming (`son-core`, `son-ipc`):**
   - `SonOrchestrator` maintains active `CancellationToken`s (`active_cancels`) and bounded `StreamSessionState` queues (`stream_sessions` + `tokio::sync::Notify`) cleaned up on drain or `120s` TTL.
   - `HostAgent::start_streaming_request` validates `InterfaceRequest` and binds trusted `SecurityContext` before spawning streaming execution.
   - `ProtocolDispatcher` exposes `chat_stream_start`, `chat_stream_next` (event-driven `Notify` wait), and `chat_stream_cancel`.
5. **WPF Desktop Client (`SON.Desktop`):**
   - `NamedPipeIpcClient.SendChatV5StreamAsync` polls `chat_stream_next` in real time, fires incremental `ChatStreamWireEventDto` callbacks straight into `ChatViewModel` via `UiThread.Run`, and dispatches `chat_stream_cancel` immediately upon `StopGenerationCommand`.

---

## 2. Verified Test Evidence

- `cargo test -p son-providers`: **4 passed, 0 failed**
  - `sse::tests::parses_crlf_comments_multiline_data_and_split_utf8`
  - `sse::tests::flushes_trailing_event_without_final_blank_line`
  - `tests::tier_b_mock_http_streams_openai_anthropic_gemini_tools_utf8_and_cancel` (proving OpenAI TTFT < total latency, split 4-byte emoji `🚀`, chunked tool-call argument assembly, <2s mid-stream cancellation against a 10s stalled server, malformed SSE handling, Anthropic tool+text SSE, Gemini `:streamGenerateContent?alt=sse` with header-only key, and `LocalOnly` block)
- `cargo test -p son-ipc --lib named_pipe`: **2 passed, 0 failed**
  - `named_pipe::tests::streams_chat_deltas_and_cancels_over_windows_named_pipe`
- `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release`: **65 passed, 0 failed, 0 skipped**
  - Including `Test39_ChatViewModel_StreamsIncrementalDeltasAndCancelsOverIpc`
