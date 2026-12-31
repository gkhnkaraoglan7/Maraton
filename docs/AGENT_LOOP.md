# MARATON Agent Loop

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge Faz 7 Agent Loop sözleşmesidir. Model akıl yürütür. MARATON Core görev yaşam döngüsünü yönetir. Güncel geliştirme fazı Faz 8'dir; Faz 8 tamamlanmış sayılmaz.

Kod, test ve canlı doğrulama ayrı durumlardır. Canlı Qwen3.5-9B bağlantısı doğrulanmamıştır. Mock testlerin geçmesi `live_verified` anlamına gelmez.

## Sorumluluk ayrımı

| Bileşen | Sorumluluk | Durum |
| --- | --- | --- |
| Qwen3.5-9B | Hedefi analiz eder, plan veya karar üretir | implemented (istemci); live_verified değil |
| MARATON Core | Görev oluşturur, turları sınırlar, kararı sınıflandırır | kod/test: implemented, tested; canlı Qwen: bekliyor |
| Policy Engine | Araç izni ve risk kararı | implemented |
| Tool Gateway | Çağrıyı hazırlar, çalıştırmaz | implemented |
| Verification Engine | Bağımsız kanıt | Faz 8 `in_progress`; kod ve testler gelişiyor; canlı doğrulama yok; faz tamamlanmış değil |
| Araç yürütme | Terminal, dosya, tarayıcı, host | not_implemented |

Python sabit görev rotaları karar merkezi değildir.

## Veri akışı

1. `create_task` benzersiz görev kimliği üretir ve göreve özel `ConversationContext` açar.
2. Görev bağlamına merkezi Agent System Prompt ve kullanıcı hedefi yazılır.
3. `run_task` görevi `Running` yapar.
4. Core, `ModelClient` üzerinden modeli çağırır. `OpenAiCompatibleClient` ayrıntılarına bağlanmaz.
5. Yanıt sınıflandırılır.
6. Plan varsa Core doğrular. Doğrulanmamış serbest metin plan sayılmaz.
7. Araç çağrısı varsa parser, Registry, şema, Policy Engine ve `prepare_call` sırası uygulanır.
8. Hazırlanan çağrı yürütülmez. Görev `AwaitingToolExecution` durumunda bekler.
9. Nihai cevap `Completed` ve `completion_claim=true` üretir.
10. Core Verification Engine'i çağırır. `verified_success` yalnızca `Verified` sonucunda true olur.

## Görev durumları

| Durum | Anlam |
| --- | --- |
| `Created` | Görev oluşturuldu, döngü başlamadı |
| `Running` | Model turu veya karar işleniyor |
| `Planning` | Core doğrulanmış planı kaydetti, sonraki tur bekleniyor |
| `AwaitingToolExecution` | Gateway çağrıyı hazırladı; yürütme yok |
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

Model tool call → parser → Registry → JSON schema → Policy Engine → Gateway `prepare_call`

Model risk veya izin belirleyemez. Gateway atlanamaz. `execution_performed` false kalır. Sahte tool sonucu konuşmaya yazılmaz.

`Completed`, modelin kullanıcıya verdiği nihai cevap anlamındadır. `verified_success` bağımsız kanıt olmadan true olamaz.

## API

- `create_task`
- `run_task`
- `task_status`
- `cancel_task`
- `set_agent_limits`

`ask_model` tek tur uyumluluk yolu olarak durur. Agent Loop değildir.

## Test ve canlı doğrulama

Deterministik testler `test-support` ve scripted `ModelClient` kullanır. Gerçek ağ, model, terminal veya host işlemi yoktur.

Agent Loop kod/test durumu: `tested`. Canlı Qwen Agent Loop: `not_implemented` / yapılmadı. `live_verified` değildir.

Verification Engine durumu Agent Loop'tan ayrıdır: Faz 8 geliştirme aşamasındadır. Browser, GUI ve canlı Process collector tamamlanmış değildir.
