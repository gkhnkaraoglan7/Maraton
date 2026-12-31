# MARATON Doğrulama

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bir işlem, model tamamlandığını söyledi diye başarılı kabul edilmez. Sonucu ayrı Verification Engine doğrular.

Faz 8 Independent Verification & Evidence Engine geliştirme aşamasındadır. Bu belge mevcut Rust kodunun gerçek durumunu yansıtır. Faz 8 tamamlanmış değildir. Kodda bulunmayan özellik `implemented` yazılmaz.

Bağımsız doğrulama çekirdeği File, Command ve Browser kanıtını kapsar. GUI kanıt sözleşmesi `GuiEvidenceModel` ve `GUI_COLLECTOR_PHASE=phase_12_dependency` ile tanımlıdır. `GuiEvidenceCollector::collect_live` `NotImplemented` döner; GUI kuralı `Verified` üretmez. GUI collector uygulaması Faz 12 bağımlılığıdır. Bu, Faz 8 kabulünü düşürmez. GUI collector zorunlu kabul sınırı kullanıcı onayı olmadan değiştirilmez.

Rust `maraton-verification`: `in_progress`. Depoda motor, evidence modeli, dosya collector, komut collector, kural değerlendirme, kalıcı depo, audit ve Core bağlantısı vardır; faz kapanışı yapılmamıştır. Python `src/maraton/verify`: `in_progress`. Python paketi ikinci bir Verification Engine değildir; `ctypes` ile `maraton-verify-ffi` üzerinden aynı Rust motorunu çağırır. FFI çağrısı önce `maraton_verify_pin_root` ile sabitlenmiş köke kilitlidir. Sabitleme sırasında kök `MARATON_PROJECT_ROOT` ile eşleşmelidir. Pin sonrası ortam değişkeni değişse de kök değişmez. Pin yokken FFI ortam değişkeninden kök seçemez. Çağıranın keyfî `root` değeri reddedilir. Python kütüphanesi ABI sürümünü doğrular. Python model çıktısı, collector kimliği veya dış JSON ile `Verified` üretemez. Rust kütüphanesi yoksa sonuç `Error` olur ve başarı sayılmaz. Canlı araç çıktısıyla doğrulama: `live_verified` değil. Canlı senaryoda gerçek dosya hash doğrulaması `Verified` üretebildi. Gerçek `terminal.run` yürütmesinden Command Evidence ve gerçek Firefox sayfa gözleminden Browser Evidence toplanabilir; GUI collector eksiktir. Bu, Faz 8 kapanışı değildir. `completion_claim` ile `verified_success` aynı şey değildir. Gerçek araç sonucu bağımsız verification değildir. Exit code 0 görev başarısı değildir.

## Temel ayrım

| Alan | Anlam |
| --- | --- |
| `completion_claim` | Model görevin tamamlandığını iddia etti |
| `verified_success` | Verification Engine yeterli bağımsız kanıtla başarıyı doğruladı |

Bu iki alan aynı şey değildir. Model cevabı `verified_success` değerini değiştiremez. Kanıt yoksa `Verified` üretilmez.

## Durumlar

| Durum | Anlam |
| --- | --- |
| `Verified` | Kurallar ve bütünlüğü sağlam kanıtlar yeterli |
| `Failed` | Kanıt var ama beklenen koşul sağlanmadı; dosya yok veya hash yanlış |
| `InsufficientEvidence` | İddia var, doğrulama kuralı veya yeterli kanıt yok |
| `NotImplemented` | İlgili canlı collector veya kural değerlendirmesi bu aşamada yok |
| `Error` | Kontrol sırasında sistem/IO hatası |

Bu durumlar birbirinin yerine kullanılmaz. `Error`, `Failed`, `InsufficientEvidence` ve `NotImplemented` başarı sayılmaz.

## Evidence modeli

Her kayıt şu alanları taşır:

- `evidence_id`
- `task_id`
- `evidence_type`
- `source`
- `collected_at`
- `content` veya `content_ref`
- `content_hash`
- `metadata`
- `collector_id`
- `integrity_status`

Kanıt türleri: `file`, `command_output`, `browser_snapshot`, `gui_state`.

Bütünlük SHA-256 ile kontrol edilir. UTF-8 dosya içeriği `content` alanında, ikili dosya `content_ref` ile scope içindeki yolda saklanır. Mükerrer kayıt `(task_id, evidence_type, content_hash, source)` ile reddedilir. Hash uyuşmazlığı bütünlüğü bozar. Hassas içerik loglanmaz.

Collector kimliği string olarak yazılmak güven sınırı değildir. Güven, crate içindeki provenance mührüne bağlıdır. Dış çağıran `Evidence` üreterek veya `collector_id` alanını doldurarak güvenilir köken oluşturamaz. `Evidence::trusted` public API değildir.

Kalıcı kayıtta `provenance` saklanır, ancak SQLite metni tek başına güvenilir enum'a çevrilmez. Yüklenen kayıt `Untrusted` başlar. Dosya kanıtı ancak gerçek collector scope ve SHA-256 kontrolünden sonra güven kazanır. Komut kanıtı ancak gerçek yürütme makbuzu, SHA-256 bütünlüğü, execution audit eşleşmesi ve `{root}/execution/index/maraton_execution.sqlite3` içindeki `command_execution_receipt.payload_sha256` bağıyla güven kazanır. Browser kanıtı aynı ilkeyle `browser_execution_receipt.payload_sha256` bağına bağlıdır. Payload veya iç hash'ler sonradan değiştirilirse bağ kopar. Dış JSON, model çıktısı veya `ingest_stored` güvenilir Command veya Browser Evidence üretemez. Komut hiç çalıştırılmadıysa `CommandOutput` kuralı `NotImplemented` döner. Browser gözlemi yoksa `BrowserSnapshot` kuralı `NotImplemented` döner. Hash bütünlüğü bozulmuş kayıt `Failed` kalır. Şema migration'ı eski command veya browser kayıtlarını otomatik güvenilir yapmaz; payload bağı olmayan kayıt `Untrusted` kalır. Bu bağ, saldırganın hem evidence hem audit veritabanını birlikte değiştirebildiği ortamda kriptografik kimlik doğrulama sağlamaz. SHA-256 bütünlük ve bağ özetidir; iki deponun birlikte yazılabildiği ortamda kimlik doğrulama yerine geçmez.

`model`, `llm` ve `assistant` kaynakları collector kimliği güvenilir görünse bile reddedilir.

## Collector durumu

| Collector | Mevcut kod | Durum |
| --- | --- | --- |
| File Evidence Collector | ProjectScope directory FD üzerinden `openat2` ile scope içi dosya açar; `fstat`, boyut sınırı, SHA-256, symlink, magic link ve nested mount kontrolü yapar | `in_progress`; birim testleri var; canlı hash testi `Verified` üretebildi; Faz 8 kapanışı yok |
| Process/Command Evidence | Gateway gerçek `terminal.run` sonucundan mühürlü makbuz üretir; collector kanonik payload üretir ve SHA-256 özetini execution receipt kaydına bağlar. Yeniden yüklemede runtime bellek gerekmez; bağ ve audit kaydı doğrulanır. `ingest_stored` ve dış JSON güvenilir kanıt yapmaz; shell yok | `in_progress`; kalıcı provenance testleri gerçek ToolExecutor hattını kapsar; Faz 8 kapanışı yok |
| Browser Evidence | Gateway gerçek Firefox/WebDriver sayfa gözleminden mühürlü makbuz üretir. Collector kanonik payload üretir ve SHA-256 özetini `browser_execution_receipt` kaydına bağlar. Navigation, click, type veya upload tek başına sayfa kanıtı üretmez. Sayfa içeriği `untrusted` kalır | `in_progress`; canlı Firefox kanıt testleri vardır; GUI collector ve Faz 8 kapanışı yok |
| GUI Evidence | Screenshot, window state ve UI element modeli vardır; girdi kontrolü yok | arayüz `implemented`; canlı collector `not_implemented` |

`BrowserSnapshot` kuralı gerçek Browser Evidence üzerindeki gözlenen URL'yi beklenen URL ile karşılaştırır. Eşleştirme: baştaki/sondaki boşluk kırpılır, şema ve host küçük harfe çevrilir, HTTP(S) için boş path `/` kabul edilir, path/query/fragment aynen kalır. Modelin URL iddiası kanıt değildir. Browser gözlemi yoksa kural `NotImplemented` döner. Yanlış URL, başka görevin kanıtı, timeout, cancellation veya bozuk kayıt `Verified` üretmez. GUI kuralı `NotImplemented` döner. `CommandOutput` kuralı gerçek Command Evidence üzerinde exit code ve stdout koşullarını, `task_id` / `execution_id` bağını, hash ve provenance bütünlüğünü kontrol eder. Başka görevin kanıtı, timeout, cancellation, kesilmiş stdout veya sahte kayıt `Verified` üretmez. Komut çalıştırılmadıysa kural `NotImplemented` döner. Desteklenmeyen canlı collector `Verified` döndürmez. Dosya kanıtı için provenance yeniden doğrulaması, scope ve SHA-256 kontrolleri durur. Üretim Browser URL Policy localhost ve özel ağı engeller; testler yalnızca açık loopback iznini kullanır.

Kod test sonuçlarının, terminal işlemlerinin, tarayıcı ve GUI işlemlerinin canlı doğrulanması bu belgede tamamlanmış gösterilmez.

## Kurallar

Core, doğrulama kuralını model metninden almaz. `VerificationRule` beklenen hash, içerik, exit code veya URL gibi açık koşullar taşır. Modelin "başarılı" demesi kural değildir. Çelişkili kanıt `Verified` olmaz. Yetersiz kanıt `Verified` olmaz.

Mevcut kural türleri: `FileHash`, `CommandOutput`, `BrowserSnapshot`, `GuiState`.

## Kalıcı saklama

Kanıtlar Memory SQLite dosyasına yazılmaz. Ayrı depo:

`{root}/evidence/index/maraton_evidence.sqlite3`

Migration tablosu vardır. Memory şema sürümü 1 ve mevcut `memories` tabloları değişmez. Memory Engine `maraton_memory.sqlite3` için tek yazıcı kalır. Evidence yazıcısı yalnızca `EvidenceStore`'dur.

Şema migration'ı tek transaction içindedir. Evidence şema sürümü 2 `provenance` sütununu ekler. Restart sonrası kayıtlar okunabilir. Bu depo Faz 8 geliştirmesinin parçasıdır; faz tamamlanmış sayılmaz.

## Audit

Verification audit olayları mevcut kodda şunları içerir: `verification_started`, `evidence_collected`, `evidence_rejected`, `hash_checked`, `verification_succeeded`, `verification_failed`, `insufficient_evidence`, `verification_error`, `verification_not_implemented`.

Kayıtlar EvidenceStore içindedir. Model bunları değiştiremez.

## Python istemcisi

Python `src/maraton/verify` karar vermez. Çağrı zinciri: Python `VerificationEngine` → `libmaraton_verify_ffi.so` `maraton_verify_pin_root` / `maraton_verify_call` → Rust `VerificationEngine`. Güvenilir kök süreçte ilk `pin_root` ile sabitlenir; sonraki `MARATON_PROJECT_ROOT` değişikliği kökü değiştirmez. `collect_file` Rust File collector'a gider. Üretim FFI `collect_command` ve `collect_browser` ayrı Gateway açıp araç çalıştırmaz; mevcut görev kanıtını okur, yoksa hata döner ve `Verified` üretmez. `test-support` derlemesi Python birim testleri için aynı Policy/Gateway hattından kanıt toplayabilir. `ingest_evidence` Python veya dış JSON'u reddeder. `verify` ve audit kayıtları Rust depoda kalır. Durumlar `Verified`, `Failed`, `InsufficientEvidence`, `NotImplemented` ve `Error` kayıpsız taşınır. `verified_success` yalnızca Rust `Verified` sonucundan gelir. Üretim FFI localhost açmaz; loopback yalnızca `test-support` derlemesi ve açık test bayrağı ile kullanılabilir. Bu istemci Faz 8 kapanışı değildir.

## Core akışı

1. Model final answer üretir.
2. Core `completion_claim=true` kaydeder.
3. Core `VerificationRequest` oluşturur. Kurallar görev üzerinde Core tarafından tutulur. Üretim CLI kuralları kullanıcının `--verify-file` / `--verify-sha256`, `--verify-command-exit` / `--verify-command-stdout` ve `--verify-url` bayraklarıyla verir. Model kural üretemez. Core dosya kanıtı, dosya araçlarıyla aynı proje kökünden toplanır. `terminal.run` gerçekten handler çalıştırdıysa Core Gateway makbuzundan komut kanıtı toplar. Gerçek sayfa gözlem aracı handler çalıştırdıysa Core Gateway makbuzundan browser kanıtı toplar.
4. Engine kanıtları değerlendirir.
5. Sonuç Core'a döner.
6. `verified_success` yalnızca `Verified` ise true olur.

Kanıtsız Agent Loop görevi `Completed` kalabilir; bu model cevabıdır, doğrulanmış başarı değildir. `Failed`, `Error`, `InsufficientEvidence` ve `NotImplemented` başarılı görev üretmez.

## Bilinçli olarak yok

- Tool sonucunun `verified_success` üretmesi
- Model stdout/stderr metninin bağımsız kanıt sayılması
- Browser açmanın veya navigate etmenin verification sayılması
- GUI kontrolü
- Kanıtsız `Verified`
- Sahte collector başarısı
- Cloud model veya fallback
- Qwen3.5-9B dışı model
- Python tarafında ikinci Verification Engine
- Python JSON veya model çıktısıyla `Verified`
- Faz 8'in tamamlandığı iddiası

Faz 9 kod/test kabulü tamamlandı ve canlı Qwen araç yürütmesi denendi; faz `live_verified` kapanışı yapılmadı. Faz 10 yapılandırılmış terminal komutu çalıştırabilir; canlı testte proje dosya araçları kullanıldı, bütün terminal/host komutları canlı doğrulanmadı. Faz 11 Firefox aracı çalıştırabilir; gerçek Firefox + Qwen canlı döngü denendi. Bunlar Verification Engine'i tamamlamaz. `ExecutionResult` ile `VerificationResult` ayrıdır. Command Evidence yalnızca MARATON yürütme hattından üretilir; model veya dış JSON bu kanıtı mint edemez. Browser Evidence yalnızca gerçek MARATON Browser Runtime gözleminden üretilir; model URL'si, dış JSON veya `ingest_stored` güvenilir Browser Evidence mint edemez. Browser gözlemi yoksa `BrowserSnapshot` kuralı `NotImplemented` döner. Browser screenshot veya DOM çıktısı makbuz, audit bağı ve provenance olmadan kanıt sayılmaz. Exit code 0 veya browser `Succeeded` görev başarısı değildir. GUI Evidence Collector bu adımda uygulanmamıştır. Tool çıktısı tek başına `Verified` veya `verified_success` üretmez. Faz 8 tamamlanmış değildir. Faz 12 henüz başlatılmadı.
