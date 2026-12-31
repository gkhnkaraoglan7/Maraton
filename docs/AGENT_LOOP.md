# MARATON Agent Loop

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge Faz 7 Agent Loop sözleşmesidir. Model akıl yürütür. MARATON Core görev yaşam döngüsünü yönetir. Güncel geliştirme fazı Faz 11'dir. Faz 8 tamamlanmış sayılmaz. Faz 9 kod/test kabulü tamamlandı. Faz 10 ve Faz 11 kod/test uygulandı; canlı doğrulama yok.

Kod, test ve canlı doğrulama ayrı durumlardır. Mock testlerin geçmesi `live_verified` anlamına gelmez. İstek bütçesi system prompt, geçmiş, araç kataloğu, çıktı rezervi ve güvenlik payını birlikte sayar. Token tahmini yaklaşıktır; üretimde llama.cpp tokenizer kullanılabilir. `reasoning_content` nihai cevap değildir. Assistant `tool_calls` geçmişte saklanır. Deny ve araç hataları modele yapılandırılmış tool mesajı olarak döner.

## Sorumluluk ayrımı

| Bileşen | Sorumluluk | Durum |
| --- | --- | --- |
| Qwen3.5-9B | Hedefi analiz eder, plan veya karar üretir | implemented (istemci); live_verified değil |
| MARATON Core | Görev oluşturur, turları sınırlar, kararı sınıflandırır | kod/test: implemented, tested; canlı Qwen: bekliyor |
| Policy Engine | Araç izni ve risk kararı | implemented |
| Tool Gateway | Çağrıyı hazırlar; `invoke_call` ile Executor'a verir | implemented, tested |
| Verification Engine | Bağımsız kanıt | Faz 8 `in_progress`; kod ve testler gelişiyor; canlı doğrulama yok; faz tamamlanmış değil |
| Tool Executor | İzinli handler'ı çalıştırır | implemented, tested; canlı Qwen yok |
| Terminal / OS araçları | Yapılandırılmış komut ve proje dosya/süreç/uygulama gözlemi | Faz 10 kod/test; canlı doğrulama yok |
| Browser araçları | Firefox gezinme, okuma ve etkileşim | Faz 11 kod/test; canlı Qwen yok |
| GUI adaptörleri | Faz 12 | not_implemented |

Python sabit görev rotaları karar merkezi değildir.

## Veri akışı

1. `create_task` benzersiz görev kimliği üretir ve göreve özel `ConversationContext` açar.
2. Görev bağlamına merkezi Agent System Prompt ve kullanıcı hedefi yazılır.
3. `run_task` görevi `Running` yapar.
4. Core, `ModelClient` üzerinden modeli çağırır. `OpenAiCompatibleClient` ayrıntılarına bağlanmaz.
5. Yanıt sınıflandırılır.
6. Plan varsa Core doğrular. Doğrulanmamış serbest metin plan sayılmaz.
7. Araç çağrısı varsa parser, Registry, şema, Policy Engine, onay ve Executor sırası uygulanır.
8. Görev yürütme sırasında `AwaitingToolExecution` olur. Sonuç tool mesajı olarak bağlama yazılır ve döngü `Running` ile sürer.
9. Nihai cevap `Completed` ve `completion_claim=true` üretir.
10. Core Verification Engine'i çağırır. `verified_success` yalnızca `Verified` sonucunda true olur. Tool sonucu verification yerine geçmez.

## Görev durumları

| Durum | Anlam |
| --- | --- |
| `Created` | Görev oluşturuldu, döngü başlamadı |
| `Running` | Model turu veya karar işleniyor |
| `Planning` | Core doğrulanmış planı kaydetti, sonraki tur bekleniyor |
| `AwaitingToolExecution` | Gateway/Executor çağrıyı işliyor; tamamlanınca `Running` döner |
| `NeedsUserInput` | Model kullanıcıdan bilgi istedi |
| `Completed` | Model nihai cevap verdi; harici işlem başarısı değildir |
| `Failed` | Hata, geçersiz karar, sınır veya zaman aşımı |
| `Cancelled` | İptal |

Geçersiz geçişler reddedilir. `Created` doğrudan `Completed` olamaz. Terminal durumdan `Running` dönüşü yoktur.

## Karar sınıfları

- `FinalAnswer`
- `ContinuePlanning`
- `ToolCallRequested`
- `NeedsUserInput`
- `ModelError`
- `InvalidDecision`

Boş yanıt, bozuk JSON, eksik alan veya yapılandırılmamış `tool_call` başarı sayılmaz.

Düz metin, araç çağrısı yoksa `FinalAnswer` kabul edilir. JSON karar biçimi tercih edilir.

## Sınırlar

Sınırlar `AgentLimits` içinde toplanır:

- `max_turns`
- `task_timeout_ms`
- `model_timeout_ms`
- `max_repeated_decisions`

İptal `CancellationToken` ile yapılır. İptalden sonra yeni model çağrısı yapılmaz.

Görev bağlamı başka göreve kopyalanmaz. Bellek kayıtları konuşma geçmişine karıştırılmaz. Compactor yoksa bağlam taşması `Failed` olur.

## Araç güvenliği

Sıra:

Model tool call → parser → Registry → JSON schema → Policy Engine → Gateway `invoke_call` → Executor

Model risk veya izin belirleyemez. Gateway atlanamaz. Executor handler öncesinde idempotency anahtarını rezerve eder. `execution_performed` yalnızca başarılı handler sonrası true olabilir. `handler_invoked` handler çağrısını ayrıca tutar. Tool sonucu konuşmaya yazılır; başarı kanıtı sayılmaz. `run_task` görevi HashMap dışına almaz; `task_status` ve `cancel_task` görev kaydını görmeye devam eder.

`Completed`, modelin kullanıcıya verdiği nihai cevap anlamındadır. `verified_success` bağımsız kanıt olmadan true olamaz.

## API

- `create_task`
- `run_task`
- `task_status`
- `cancel_task`
- `set_agent_limits`

`ask_model` tek tur uyumluluk yolu olarak durur. Agent Loop değildir.

## Test ve canlı doğrulama

Deterministik testler `test-support` ve scripted `ModelClient` kullanır. Faz 10 Agent Loop testi scripted model ile `terminal.run` çağırır. Faz 11 Agent Loop testi scripted model ile `browser.status` çağırır. Bunlar canlı Qwen `live_verified` sayılmaz.

Agent Loop kod/test durumu: `tested`. Canlı Qwen Agent Loop: `not_implemented` / yapılmadı. `live_verified` değildir.

Verification Engine durumu Agent Loop'tan ayrıdır: Faz 8 geliştirme aşamasındadır. Canlı Browser, GUI ve Process collector tamamlanmış değildir.
