# MARATON Mimarisi

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`. Eski `verified` kayıtları Python güvenlik katmanının önceki doğrulamasını korur. `planned` henüz başlanmamış işi gösterir. Kod, test ve canlı doğrulama ayrı durumlardır.

Bu belge güncel geliştirme fazı olan Faz 11 durumunu yansıtır. Faz 8 kodu vardır; Accepted sayılmaz. Faz 12 henüz başlatılmadı. Agent Loop ile Verification Engine ayrı durumlardır. Karar döngüsü Core içinde vardır. Bağımsız doğrulama kanıt olmadan başarı üretmez. GUI kontrol adaptörü yoktur; salt okunur GUI gözlem collector'ı Verification Engine içindedir. Terminal komutları serbest shell metniyle çalışmaz. Browser kontrolü Firefox/geckodriver üzerindendir.

Faz 8 çekirdeği File, Command, Browser ve salt okunur GUI gözlem collector'larıdır. GUI kontrolü, mouse ve klavye Faz 12 `phase_12_dependency`dir. GUI gözlemi yokken `GuiState` `Verified` üretmez.

GUI Evidence sınırı: `maraton-gui-collector` ayrı host UID (`maraton-collector`) altında çalışan daemon'dır ve `/var/lib/maraton-gui-collector` (`0700`) dizinine sahiptir. `maraton-gui-portal-broker` oturum UID'sinde `systemd --user` servisi olarak çalışarak GNOME/Wayland, AT-SPI ve `xdg-desktop-portal` erişimini anonim `memfd` descriptor'larıyla (`0600`) sağlar ve diskte observation dosyası açmaz. Linux `memfd` `nlink == 0` taşır; helper ve okuyucu bu değeri yalnızca gerçek `memfd` için kabul eder. Capture helper kapandıktan sonra mühürlenir; okuyucu `F_SEAL_WRITE|GROW|SHRINK|SEAL` yoksa PNG'yi reddeder. Üretim Core taşınabilir varsayılanları `config/maraton.toml` `[gui]` bölümünden yükler; `MARATON_APP_CONFIG` açık ve boş değilse her zaman bu dosya önceliklidir, bulunamaz veya bozuksa başka dosyaya sessiz düşülmez. Makineye özel UID/soket değerleri repository dışı `${XDG_CONFIG_HOME:-$HOME/.config}/maraton/gui-runtime.toml` (`0600`, dizin `0700`) dosyasından yüklenir. Tracked `config/maraton.toml` sabit host UID içermez. Broker yapılandırılmış üretim yolunda GUI oturumunun varlığını Core sürecinin `WAYLAND_DISPLAY`/`DISPLAY` ortamı değil, broker `health()` yanıtı belirler. Broker oturum bağı `health()` yanıtındaki `session_id_hash` ile doğrulanır ve `capture_observation()` / `revalidate_gui_evidence()` sırasında aynı değere kilitlenir. Collector, broker veya UID yapılandırması eksikse ya da broker bağlantısı başarısızsa `collect_gui` fail-closed reddeder; yerel helper yoluna sessiz fallback yoktur. `gui-runtime.toml` güncellemeleri aynı dizindeki `.gui-runtime.lock` (`0600`, hedef kullanıcı) üzerinde `flock` ile serileştirilir. Aynı-UID yerel yol yalnızca `test-support` altındaki açık `allow_insecure_local_gui_storage_for_tests()` ile, yerel helper yalnızca `allow_local_gui_helper_for_tests()` ile açılır. Kalıcı screenshot yalnızca ayrı UID collector deposunda `collector://gui/{observation_id}/screenshot.png` olarak tutulur; ana uygulama `/var/lib/maraton-gui-collector` dizinine doğrudan erişemez. Model veya Tool Gateway bu sahipliği değiştiremez.

Helper zaman aşımı, çökme veya geçersiz JSON collect hatasıdır; `Verified` üretilmez. Collector yeniden başlatıldığında Engine evidence kökünü ve collector listesini tarar, yarım observation dizinlerini ve receipt/dosya uyuşmazlığını orphan olarak işaretler. Orphan otomatik silinmez. Soket erişimi `maraton-collector` grubu ve `SO_PEERCRED` ile sınırlanır. Yetkisiz UID bağlantısında sunucu Security yanıtını ilettikten sonra istemcinin okumasını bekler; bağlantıyı yanıt gitmeden kapatmaz. Bu bekleme kabul döngüsünü durdurmaz. Faz 8 kapanışı otomatik değildir.

Canlı test çalıştırılması fazın `live_verified` kapanışı değildir. Faz 6: yerel Qwen3.5-9B ModelClient gerçek llama.cpp sunucusuna bağlandı; canlı bağlantı, streaming ve tool-call senaryoları denendi; `live_verified` kapanışı henüz yapılmadı. Faz 7: gerçek Qwen ile Agent Loop A–H senaryoları çalıştırıldı; `live_verified` kapanışı henüz yapılmadı. Faz 8: gerçek dosya hash doğrulaması `Verified` üretebildi; Command ve Browser Evidence gerçek yürütme/gözlem makbuzundan toplanabilir; salt okunur GUI gözlemi toplanabilir; Python istemci Rust motora bağlıdır; faz kapanışı yoktur. Faz 9: gerçek Qwen ile araç yürütme ve sonuçların modele dönmesi canlı senaryolarda denendi; `live_verified` kapanışı yapılmadı. Faz 10: canlı testte proje dosya araçları kullanıldı; bu, bütün terminal/host komutlarının canlı doğrulandığını kanıtlamaz. Faz 11: gerçek Firefox + gerçek yerel Qwen ile canlı browser döngüsü çalıştırıldı; ilk deneme plan tekrarı nedeniyle başarısız oldu; ikinci deneme başarılı oldu. Canlı G senaryosu test harness içinde `allow_browser_loopback_for_tests()` kullandı. Üretim yolunda localhost engeli `localhost_blocked` olarak duruyor.

Üretim görev yürütmesi Rust Core CLI ve yerel Qwen3.5-9B üzerindedir. `python -m maraton` karar vermez; derlenmiş Rust `maraton` CLI'yi başlatır. Python `policy.engine`, `tools.gateway` ve `memory.engine` referans/legacy katmandır; üretim giriş noktası bunları import etmez. Python kodu silinmedi; bütün sistem tamamen Rust'a taşınmış değildir. `project_root` dosya/terminal kapsamıdır. `memory_root` SQLite bellek köküdür. İkisi ayrıdır.

CLI çıkış kodu: `0` yalnızca `Completed` ve `verified_success`; `1` `Failed`; `2` tamamlandı ama doğrulanmadı veya model yok; `3` `NeedsUserInput`; `4` `AwaitingApproval`; `5` verification `Error`; `64` CLI kullanım hatası; `130` `Cancelled`. JSON `completion_claim`, `verified_success`, `real_success` ve `verification_status` ayrı alanlardır.

## Tek karar merkezi

| Kural | Durum |
| --- | --- |
| Kullanıcı girdisini MARATON Core karşılar | implemented, tested |
| Planlama ve karar Core tarafından yönetilir | implemented, tested |
| Araç seçimi Core tarafından yapılır | implemented, tested |
| Model karar sürecine yardım eder | implemented, tested; live_verified değil |
| Model güvenlik politikasını geçersiz kılamaz | verified |
| Araçlar yeni ajan veya kontrol döngüsü başlatamaz | verified |
| Harici ajan yalnızca sınırlı iş yapar | planned |

MARATON Core tek planlayıcı olacaktır. Agent Zero, Letta, Hermes veya başka bir ajan Core'un yerine geçemez.

Harici ajanlar kapalıdır. Durum: `not_implemented`. Yapılandırmada `external_agents = "disabled"`.

Model, Core'un karar merkezine yardım edecek temel bileşendir. Model doğrudan araç çalıştıramaz. Araç çağrıları Gateway üzerinden geçer. Policy Engine tek güvenlik karar merkezidir. Yürütme yalnızca Core'un Gateway `invoke_call` yolu ile olur.

## Modüller

Python paketi referans uygulamadır. Rust crate'leri aynı sorumlulukları taşır.

| Modül | Python | Rust crate | Rust durum |
| --- | --- | --- | --- |
| Core | not_implemented | `maraton-core` | implemented, tested (Agent Loop; üretim Qwen istemcisi; test DI yalnızca `test-support`; canlı Qwen A–H senaryoları çalıştı; `live_verified` kapanışı yok) |
| Policy | verified | `maraton-policy` | implemented |
| Tools / Gateway | verified (karar kapısı) | `maraton-tools` | implemented, tested (Registry, Gateway, Executor, terminal/OS ve browser araçları; canlı Qwen araç dönüşü denendi; `live_verified` değil) |
| Memory | verified | `maraton-memory` | implemented |
| Model | not_implemented | `maraton-model` | implemented (Qwen3.5-9B / llama.cpp istemcisi; kod tamamlandı; canlı bağlantı, streaming ve tool-call denendi; `live_verified` kapanışı yok) |
| Verification | in_progress (Rust istemcisi; bağımsız motor değil) | `maraton-verification` | Faz 8 Implemented / Unit tested / Integration tested; GNOME/Wayland canlı collector denendi; `accepted` ve `live_verified` değil |
| API | not_implemented | `maraton-api` | implemented (sunucu yok) |
| Adapters | not_implemented | yok | not_implemented |
| Learn | not_implemented | bellek skill yaşam döngüsü | implemented (kod çalıştıran skill yok) |

Bağımlılık yönü: `maraton-core` → policy, tools, memory, model, verification. `maraton-tools` → policy. `maraton-api` → core. Memory bağımsızdır. Döngüsel bağımlılık yoktur.

Model katmanı araç çalıştırmaz. Gateway her çağrıda Policy Engine kararını yeniden uygular. `prepare_call` yürütmez. `invoke_call` yalnızca izinli çağrıda, atomik idempotency rezervasyonundan sonra handler çalıştırır. `execution_performed` yalnızca başarılı handler ve output schema sonrası true olabilir. `handler_invoked` handler çağrısının kendisini izler.

## ModelClient mimarisi

Eski senkron `chat` arayüzü streaming ve uçuştaki iptali karşılayamazdı. Faz 6'da `ModelClient` async hale getirildi.

Gerekçe:

- SSE akışı ağ beklerken olay üretmelidir.
- İptal, istek devam ederken uygulanmalıdır.
- Tokio zaman aşımı, iptal ve mock HTTP sunucusu için çalışma zamanı sağlar.
- reqwest, OpenAI-uyumlu HTTP ve gövde akışı için kullanılır. Varsayılan özellikler kapalıdır; `json`, `stream`, `rustls` ve `charset` açıktır.

`ModelClient` işlemleri:

- `chat`
- `chat_stream`
- `health_check`
- `cancel`
- `provider_status`

İstek alanları: `messages`, `model`, `tools`, `tool_choice`, `temperature`, `max_tokens`, `timeout`.

Yanıt alanları: `content`, `reasoning_content`, `tool_calls`, `finish_reason`, `usage`, `model`, `request_id`. `reasoning_content` nihai cevap değildir.

`MaratonCore::open` ve `open_configured` üretim API'sidir. İkisi de yalnızca `config/models.toml` üzerinden yerel `Qwen3.5-9B` llama.cpp istemcisi oluşturur. `open_with_model`, `open_disconnected`, `set_model` ve `DisconnectedModelClient` üretim derlemesinde yoktur. Bunlar yalnızca varsayılan olmayan `test-support` özelliğiyle açılır. Üretim Core örneğinde model değişimi public API üzerinden yapılamaz. `ask_model` önce `verify_ready` çağırır. Bu tek tur uyumluluk yoludur. Çok turlu karar döngüsü `run_task` içindedir.

## Tek model

Ana model `Qwen3.5-9B` `Q4_K_M`'dir. Çalıştırma yeri yerel llama.cpp `llama-server`'dır. Uç nokta `http://127.0.0.1:8080/v1`'dir.

Bulut API'si, OpenAI bulutu, Ollama `qwen3.5:4b` ve başka sağlayıcı yedek değildir. Model yoksa `ModelUnavailable` döner. Başka modele geçilmez. Her HTTP isteği yalnızca `self.config.model` gönderir. `request.model` doluysa ve yapılandırmadan farklıysa istek reddedilir; HTTP çıkmaz.

`config/models.toml` içinde `allow_fallback = false` ve `allow_cloud = false` zorunludur. Uç nokta URL parser ile ayrıştırılır. Yalnızca `http` şeması ve `127.0.0.1`, `localhost` veya `::1` hostname kabul edilir. Kullanıcı bilgisi, uzak hostname, geçersiz port ve `/v1` dışı yapı reddedilir. Metin başlangıcına güvenilmez.

## Provider interface

`ModelProvider` taşıma katmanını soyutlar. Tek gerçek sağlayıcı yerel llama.cpp'dir. llama.cpp Chat Completions için OpenAI-uyumlu protokol konuşur. Bu, OpenAI bulutuna bağlanmak anlamına gelmez.

Core, llama.cpp sunucusunu kendisi başlatmaz. Canlı kabul koşusunda yerel Qwen3.5-9B sunucusuna bağlanıldı; canlı bağlantı, streaming ve tool-call senaryoları denendi. Bu deneme Faz 6 `live_verified` kapanışı değildir.

## OpenAI-uyumlu protokol

İstemci yapılandırılmış `base_url` altındaki `/chat/completions` yoluna gider. Sağlık kontrolü kökendeki `/health` yoluna gider. Model listesi `/v1/models` üzerinden okunur.

Sağlık kontrolünün başarılı olması sistemi hazır saymaz. `verify_ready` çalışan model kimliğinin `Qwen3.5-9B` olduğunu ayrıca doğrular. Kimlik doğrulanamazsa sistem hazır kabul edilmez.

Varsayılan uç nokta: `http://127.0.0.1:8080/v1`.

İstemci yönlendirmeyi ve ortam proxy'sini kapatır. Varsayılan bağlantı yalnızca yapılandırılmış uç noktaya yapılır.

Yanıtta zorunlu alanlar doğrulanır. Eksik `choices`, `message` veya bozuk JSON reddedilir. Bilinmeyen ek alanlar yok sayılır; zorunlu alanların yerine geçemez.

Model ayarlarının tek kaynağı `config/models.toml` dosyasıdır. `config/maraton.toml` yalnızca `model.config_path = "config/models.toml"` tutar. API anahtarı dosyaya yazılmaz; `MARATON_MODEL_API_KEY` ortam değişkeninden okunur.

## Streaming

`chat_stream` Server-Sent Events okur. Desteklenen olaylar:

- içerik deltası
- tool call deltası
- finish reason
- usage
- akış tamamlanması
- akış hatası
- iptal

Parçalı tool call JSON birleştirilir. Eksik JSON tamamlanmış çağrı sayılmaz ve Gateway'e verilmez.

## Tool calling

Model araç seçebilir. Gördüğü katalog `ToolGateway.list_tools_for_model` ile üretilir ve Policy Engine kararıyla tutarlıdır.

Model şu alanları üretebilir: `tool_id`, `arguments`, `call_id`.

Öncelik yapılandırılmış OpenAI-uyumlu `tool_calls` alanındadır. Bu alan yoksa `content` içindeki Qwen XML ayrıştırılır. Qwen3.5 biçimi `<tool_call>`, `<function=...>`, `<parameter=...>` kullanır. Parser genel XML motoru değildir.

Parser birden fazla çağrıyı, özel karakterleri ve satır sonlarını destekler. Kapanmamış `tool_call`, yinelenen parametre, iç içe veya sahte çağrı reddedilir. Bilinmeyen parametre şema ile reddedilir.

Parser araç çalıştırmaz. Yalnızca çağrı adayı üretir. Policy ve Gateway denetimi devam eder.

Doğrulama:

- `tool_id` boş olmayan string olmalıdır
- `arguments` JSON object olmalıdır
- `call_id` benzersiz olmalıdır
- eksik veya bozuk alan reddedilir
- modelin gönderdiği risk veya izin dikkate alınmaz

Doğrulanmış çağrılar Gateway'e `prepare_call` veya Core üzerinden `invoke_call` ile verilebilir. `tool_calls` üretmek tek başına araç çalıştığı anlamına gelmez. Ham `execute` yolu kapalıdır.

## Context yönetimi

`ConversationContext` system, user, assistant ve tool mesajlarını tutar.

Token sayısı gerçek tokenizer değildir. Karakter sayısı da kullanılmaz. Yaklaşık kelime ve noktalama sayısıdır; bu durum `TokenCountKind::Approximate` ile belirtilir.

Bütçe aşılırsa:

1. Eski konuşma parçaları belirlenebilir.
2. `HistoryCompactor` ayrı arayüzdür.
3. Görev hedefi ve önemli kararlar korunmalıdır.
4. Araç sonuçları kaybedilmemelidir.
5. Bellek kayıtları konuşma geçmişine karıştırılmaz.

Bu fazda otomatik öğrenme veya geçmiş silme yoktur. Compactor yoksa taşma `ContextOverflow` olur.

## Hata yönetimi

Ayrı hata türleri: bağlantı reddi, bağlantı zaman aşımı, istek zaman aşımı, HTTP hatası, geçersiz JSON, geçersiz yanıt, geçersiz tool call, bağlam taşması, model kullanılamıyor, akış kesildi, iptal.

Yeniden deneme sınırlıdır. Bağlantı hatası, HTTP 429 ve geçici 5xx kontrollü tekrarlanır. Geçersiz JSON otomatik tekrarlanmaz. İptalden sonra istek sürmez.

## Süreç sınırları

| Süreç | Ne zaman | Durum |
| --- | --- | --- |
| MARATON görev CLI'si | Kullanıcı görevi başlatınca | implemented (Rust `maraton` CLI; `python -m maraton` karar vermez, CLI'yi başlatır) |
| Model sunucusu | Model gerektiğinde, tek örnek | Core süreci başlatmaz; canlı koşuda yerel llama.cpp kullanıldı |
| Tarayıcı | Tarayıcı görevinde, ayrı profil | implemented, tested (Firefox Snap + geckodriver; gerçek Firefox + Qwen canlı denendi; `live_verified` değil) |
| Harici ajan konteyneri | Açıkça izin verilirse | not_implemented |

Yerel Qwen3.5-9B ModelClient gerçek llama.cpp sunucusuna bağlandı. Canlı bağlantı, streaming ve tool-call senaryoları denendi. Mock HTTP ve Qwen XML testlerinin geçmesi hâlâ tek başına canlı bağlantı kanıtı değildir. Faz 6 `live_verified` kapanışı henüz yapılmadı.

## Veri akışı

Planlanan akışın bu fazdaki parçası:

1. Yapılandırılmış araç çağrısı Core üzerinden Gateway'e gelir.
2. Registry aracı bulur.
3. Input schema doğrulanır.
4. Policy Engine karar verir.
5. Gerekirse onay doğrulanır.
6. Executor handler'ı timeout ve cancellation ile çalıştırır.
7. Output schema doğrulanır.
8. Kalıcı execution audit yazılır.
9. Sonuç Core'a döner ve tool mesajı olarak modele aktarılır.

Model istemcisi bu akışa Core Agent Loop üzerinden bağlanır. Model yanıtındaki tool call doğrulanır, Gateway politika kararı üretir, izinli çağrı Executor'da çalışır. Görev yürütme sırasında `AwaitingToolExecution` olur, ardından `Running` ile döngü sürer. Durum: `implemented`, `tested`. Canlı Qwen A–H senaryoları çalıştı; `live_verified` kapanışı yapılmadı.

Bellek motoru bağımsız çalışır. Konuşma bağlamı bellek kayıtlarından ayrıdır.

Rutin bellek işlemleri onay istemez. Yüksek etkili araç çağrıları Policy Engine üzerinden kalır.

Gerçek araç yürütmesi Rust Gateway arkasındaki Executor'dadır. Durum: Rust kod/test `implemented`, `tested`. Python Gateway hazırlık kapısı olarak referans katmanda durur; üretim CLI onu kullanmaz. Canlı Qwen senaryolarında araç yürütme ve tool-result dönüşü denendi. Terminal/OS araçları Faz 10 kod/test kapsamındadır; canlıda proje dosya araçları kullanıldı, bütün terminal/host komutları doğrulanmadı. Browser araçları Faz 11 kod/test kapsamındadır; gerçek Firefox + Qwen canlı denendi. GUI adaptörü `not_implemented`; Faz 12 henüz başlatılmadı. Ayrıntı: [BROWSER_INTELLIGENCE.md](BROWSER_INTELLIGENCE.md).

## Karar döngüsü

Core Agent Loop ile Verification Engine ayrı bileşenlerdir.

| Bileşen | Kod | Test | Canlı doğrulama | Faz durumu |
| --- | --- | --- | --- | --- |
| Agent Loop | tamamlandı | mock/scripted testler geçti | A–H canlı senaryolar çalıştı | Faz 7 kod/test tamam; `live_verified` kapanışı yok |
| Verification Engine | Implemented | Unit tested, Integration tested | File/Command/Browser/GUI canlı senaryolar bu makinede çalıştı | Faz 8 Accepted değil; `live_verified` kapanışı yok |

Ayrıntı: [AGENT_LOOP.md](AGENT_LOOP.md).

Akış: kullanıcı hedefi → görev → model kararı → sınıflandırma → gerekirse plan veya Gateway/Executor → tool sonucu → yeni model kararı → `Completed`, `NeedsUserInput`, `Failed` veya `Cancelled`.

`completion_claim` modelin nihai cevabıdır. `verified_success` yalnızca Verification Engine `Verified` döndürürse true olur. Kanıt yoksa true olamaz. Model `verified_success` değerini değiştiremez. Ayrıntı: [VERIFICATION.md](VERIFICATION.md).

Gateway içindeki güvenlik sırası Python'da `verified`, Rust'ta `implemented`. Policy Engine atlanamaz.

Canlı Qwen3.5-9B ile Agent Loop A–H senaryoları çalıştırılmıştır. Mock testler `live_verified` sayılmaz. Canlı test çalıştırılması fazın `live_verified` kapanışı değildir. `completion_claim` ile `verified_success` aynı şey değildir. Gerçek araç sonucu bağımsız verification değildir.

## Doğrulama motoru

Verification Engine: Faz 8 kodu vardır; faz Accepted değildir.

Mevcut kodda görülen parçalar: bağımsız motor tipleri, evidence kaydı, SHA-256 bütünlük kontrolü, crate içi provenance mührü, File Evidence Collector, Command Evidence Collector, Browser/GUI arayüzleri, Verification Rules, ayrı SQLite evidence deposu, verification audit kayıtları ve Agent Loop sonrası `verified_success` güncellemesi. Python paketi bu motorun `ctypes` istemcisidir; ayrı karar vermez. Collector kimliği string'i tek başına güven vermez. Komut ve browser kanıtı Gateway makbuzu, execution audit eşleşmesi ve payload SHA-256 receipt bağı olmadan güven kazanmaz. Migration eski command veya browser kayıtlarını otomatik güvenilir yapmaz. SHA-256, iki deponun birlikte değiştirilebildiği ortamda kimlik doğrulama sağlamaz.

Faz 8 tamamlanana kadar uygulanmamış özellikler ve kapanış sınırları:
- Shell çalıştırma; komut kanıtı executable + argv yürütmesinden gelir
- GUI girdi kontrolü, mouse ve klavye
- Faz 8 `live_verified` veya `accepted` kapanışı
- Python `src/maraton/verify` Rust istemcisi `in_progress`; ikinci Python Verification Engine yoktur; Faz 8 kapanışı yoktur

Bu makinede File, Command, Browser ve GUI canlı koşuları kaydedilmiştir. Kayıt, fazın `live_verified` kapanışı değildir.

Canlı olmayan collector `Verified` döndürmez. GUI gözlemi yoksa `GuiState` kuralı `NotImplemented` üretir. `CommandOutput` kuralı gerçek Command Evidence yoksa `NotImplemented` üretir. `BrowserSnapshot` kuralı gerçek Browser Evidence yoksa `NotImplemented` üretir. Dışarıdan sağlanan veya saklanmış doğrulanmamış komut veya sayfa çıktısı güvenilir kanıt sayılmaz.

Gerçek araç yürütmesi: Rust Executor `implemented`, `tested`. `execution_enabled()` true olur. Canlı Qwen araç yürütmesi denendi; `live_verified` kapanışı yapılmadı. Faz 10 terminal sonucu ve Faz 11 browser sonucu ExecutionResult üretir; VerificationResult ayrı kalır. Command collector gerçek yürütme makbuzundan kanıt üretir; komut çalışmadıysa `CommandOutput` kuralı `NotImplemented` döner. Browser collector gerçek sayfa gözlemi makbuzundan kanıt üretir; gözlem yoksa `BrowserSnapshot` kuralı `NotImplemented` döner. Tool sonucu `verified_success` üretmez. GUI gözlem collector'ı salt okunurdur; GUI kontrolü canlı değildir.

## Araç yürütme

Hazırlama, politika, onay, execution, execution sonucu ve bağımsız verification ayrı adımlardır.

- Hazırlama: `prepare_call` şema ve Policy kararını üretir, handler çalıştırmaz.
- Politika: allow/deny/requires_approval.
- Onay: tek kullanımlık, süre ve argüman hash kontrolü.
- Execution: Executor doğrulanmış argümanla handler çalıştırır.
- Execution sonucu: yapılandırılmış `ExecutionResult`.
- Verification: yalnızca Verification Engine `verified_success` üretir.

Kalıcı audit `{root}/execution/index/maraton_execution.sqlite3` dosyasındadır. Memory ve Evidence SQLite dosyaları kullanılmaz. Audit yazılamazsa execution başarılı sayılmaz. `ToolExecutor` dışarı açılmaz; yürütme yalnızca Gateway `invoke_call` ile başlar.

Idempotency anahtarı handler öncesinde `BEGIN IMMEDIATE` transaction ve `PRIMARY KEY` ile rezerve edilir. Aynı veritabanına bağlı ikinci bağlantı aynı anahtarı alamaz. Rezervasyon durumları: `reserved`, `handler_started`, `completed`, `uncertain`. `handler_invoked` handler'ın gerçekten çağrıldığını, `side_effect_state` ise `none` / `possible` / `applied` / `unknown` ayrımını tutar. `execution_performed` yalnızca başarılı handler ve geçerli output schema sonrası true olabilir. Handler çalıştıktan sonra final audit yazımı başarısız olsa bile `handler_invoked` kaybolmaz; sonuç `audit_failed` kalır ve başarı iddiası üretilmez. Yarım rezervasyon retry ile yeniden çalıştırılmaz. Idempotency kaydı ham argüman tutmaz. Şema sürümü 2 eski kayıtları koruyarak yeni sütunları ekler. `run_task` görevi `HashMap` dışında bırakmaz; `task_status` ve `cancel_task` aynı görev kimliğine erişebilir.

## Host ve dış sistem

Host kontrolü varsayılan kapalıdır ve Policy Engine tarafından reddedilir. Durum: `verified`.

Host bağdaştırıcıları: süreç sonlandırma, servis değiştirme, sudo/root ve paket kurulumu `not_implemented` / kapalı. Gözlem amaçlı süreç, uygulama ve paket inspect araçları Faz 10 kod/test kapsamındadır. Proje dosya araçları dirfd ve `openat2` ile köke bağlıdır; hard link okuması `st_nlink` ile, nested mount geçişi `RESOLVE_NO_XDEV` ile reddedilir. Ayrıntı: [TERMINAL_OS.md](TERMINAL_OS.md).

Browser bağdaştırıcısı: Firefox için ayrı geckodriver süreci ve izole profil. Model runtime'a doğrudan erişmez. GUI/Computer Use Faz 12'dedir. Ayrıntı: [BROWSER_INTELLIGENCE.md](BROWSER_INTELLIGENCE.md).
