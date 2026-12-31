# MARATON Agent Loop

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bu belge Faz 7 Agent Loop sözleşmesidir. Model akıl yürütür. MARATON Core görev yaşam döngüsünü yönetir. Güncel geliştirme fazı Faz 11'dir. Faz 8 tamamlanmış sayılmaz. Faz 12 henüz başlatılmadı.

Canlı test çalıştırılması fazın `live_verified` kapanışı değildir. Gerçek Qwen ile Agent Loop A–H senaryoları çalıştırıldı: model kararları, tool-call geçmişi, tool-result geri dönüşü, hata sonrası alternatif deneme ve memory erişimi test edildi. Faz 7 `live_verified` kapanışı henüz yapılmadı. Faz 9 canlı Qwen araç yürütmesi denendi; `live_verified` kapanışı yapılmadı. Faz 10 canlı testte proje dosya araçları kullanıldı; bu, bütün terminal/host komutlarının canlı doğrulandığını kanıtlamaz. Faz 11 gerçek Firefox + gerçek yerel Qwen ile canlı browser döngüsü çalıştırıldı. İlk deneme plan tekrarı nedeniyle başarısız oldu; ikinci deneme başarılı oldu. Canlı G senaryosu test harness içinde `allow_browser_loopback_for_tests()` kullandı. Üretim yolunda localhost engeli `localhost_blocked` olarak duruyor. Test sunucusunun test sonunda SIGTERM ile kapatılması normal temizliktir.

Kod, test ve canlı doğrulama ayrı durumlardır. Mock testlerin geçmesi `live_verified` anlamına gelmez. İstek bütçesi system prompt, geçmiş, araç kataloğu, çıktı rezervi ve güvenlik payını birlikte sayar. Token tahmini yaklaşıktır; üretimde llama.cpp tokenizer kullanılabilir. `reasoning_content` nihai cevap değildir. Assistant `tool_calls` geçmişte saklanır. Deny ve araç hataları modele yapılandırılmış tool mesajı olarak döner.

## Sorumluluk ayrımı

| Bileşen | Sorumluluk | Durum |
| --- | --- | --- |
| Qwen3.5-9B | Hedefi analiz eder, plan veya karar üretir | implemented (istemci); canlı bağlantı denendi; live_verified değil |
| MARATON Core | Görev oluşturur, turları sınırlar, kararı sınıflandırır | kod/test: implemented, tested; canlı Qwen A–H senaryoları çalıştı; `live_verified` kapanışı yok |
| Policy Engine | Araç izni ve risk kararı | implemented |
| Tool Gateway | Çağrıyı hazırlar; `invoke_call` ile Executor'a verir | implemented, tested |
| Verification Engine | Bağımsız kanıt | Faz 8 Implemented, Unit/Integration tested; canlı Qwen senaryoları bu makinede çalıştı; GUI kontrolü yoktur; Python istemci Rust motora bağlıdır; Accepted değil |
| Tool Executor | İzinli handler'ı çalıştırır | implemented, tested; canlı Qwen araç dönüşü denendi; `live_verified` değil |
| Terminal / OS araçları | Yapılandırılmış komut ve proje dosya/süreç/uygulama gözlemi | Faz 10 kod/test; canlıda proje dosya araçları kullanıldı; tüm host komutları doğrulanmadı |
| Browser araçları | Firefox gezinme, okuma ve etkileşim | Faz 11 kod/test; gerçek Firefox + Qwen denendi; üretim `localhost_blocked` duruyor; `live_verified` değil |
| GUI adaptörleri | Faz 12 | not_implemented; henüz başlatılmadı |

Python sabit görev rotaları karar merkezi değildir.

## Veri akışı

1. `create_task` benzersiz görev kimliği üretir ve göreve özel `ConversationContext` açar.
2. Görev bağlamına merkezi Agent System Prompt ve kullanıcı hedefi yazılır.
3. `run_task` görevi `Running` yapar.
4. Core, `ModelClient` üzerinden modeli çağırır. `OpenAiCompatibleClient` ayrıntılarına bağlanmaz.
5. Yanıt sınıflandırılır.
6. Plan varsa Core doğrular. Doğrulanmamış serbest metin plan sayılmaz.
7. Araç çağrısı varsa parser, Registry, şema, Policy Engine, onay ve Executor sırası uygulanır.
8. Görev yürütme sırasında `AwaitingToolExecution` olur. Sonuç tool mesajı olarak bağlama yazılır ve döngü `Running` ile sürer. `terminal.run` handler çalıştıysa Core Gateway makbuzundan komut kanıtı toplar. Gerçek sayfa gözlem aracı handler çalıştıysa Core Gateway makbuzundan browser kanıtı toplar.
9. Nihai cevap `Completed` ve `completion_claim=true` üretir. `finish_reason=length` kesilmiş çıktıdır; nihai cevap sayılmaz.
10. Core Verification Engine'i çağırır. `verified_success` yalnızca `Verified` sonucunda true olur. Tool sonucu verification yerine geçmez. Model kanıt üretemez. Belleğe başarı deneyimi yalnızca `verified_success=true` olduğunda yazılır; doğrulanmamış `Completed` başarı sayılmaz.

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

İptal `CancellationToken` ile yapılır. CLI, SIGINT ve SIGTERM aldığında bu jetonu iptal eder. İptalden sonra yeni model veya araç çağrısı yapılmaz. Görev zaman aşımı iptalden ayrıdır; süre dolunca görev `Failed` olur ve yeni model veya araç çağrısı başlamaz.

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

Agent Loop kod/test durumu: `tested`. Canlı Qwen Agent Loop: A–H senaryoları gerçek Qwen ile çalıştı. `live_verified` kapanışı yapılmadı.

Canlı G senaryosunda test harness `allow_browser_loopback_for_tests()` kullandı. Üretim yolunda localhost engeli hâlâ `localhost_blocked`dır. Üretim localhost politikası gevşetilmedi; genel localhost erişimi açılmadı.

`completion_claim` ile `verified_success` aynı şey değildir. Tool sonucu bağımsız verification yerine geçmez.

Verification Engine durumu Agent Loop'tan ayrıdır: Faz 8 kodu vardır; Accepted değildir. Gerçek dosya hash doğrulaması `Verified` üretebildi. Command ve Browser Evidence gerçek yürütme/gözlem makbuzundan toplanabilir. GUI kuralı varsa Agent Loop doğrulama anında salt okunur gözlem toplar; collector hatası yutulmaz ve `Verified` üretmez. GUI collector yoksa veya GUI oturumu yoksa canlı doğrulama başarısı sayılmaz. GUI kontrolü `phase_12_dependency`dir. Python verification istemcisi Rust motora bağlıdır. Faz 12 henüz başlatılmadı. `verified_success` yalnızca bağımsız `VerificationResult` üzerinden gelir.

Onay gerektiren araç çağrısı Agent Loop'u `AwaitingApproval` durumuna alır. Core onay bileti üretir; model `approval_id` üretemez. Kullanıcı onayı tam araç kimliği ve argüman hash'ine bağlıdır, tek kullanımlıktır ve süresi dolunca reddedilir. Onay yoksa handler çalışmaz.
