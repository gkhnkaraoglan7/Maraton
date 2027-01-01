# MARATON Doğrulama

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`, `in_progress`.

Bir işlem, model tamamlandığını söyledi diye başarılı kabul edilmez. Sonucu ayrı Verification Engine doğrular.

Faz 8 Independent Verification & Evidence Engine kod ve testleri depoda vardır; bağımsız inceleme ve formal kabul ayrıdır. Bu belge mevcut Rust kodunun gerçek durumunu yansıtır. Faz 8 `accepted` veya `live_verified` değildir. Kodda bulunmayan özellik `implemented` yazılmaz. Canlı senaryonun çalışması faz kapanışı değildir.

Faz 8 kodu ve kapanış kabul kriterleri `085cd389c17962c1203c842ce22720c780cea1fa` üzerinde dondurulmuştur. Bağımsız tekrar paketi: [phase8-freeze/README.md](phase8-freeze/README.md). Dondurma ve bu makinedeki önceki koşu Independently verified veya Accepted değildir.

Bağımsız doğrulama çekirdeği File, Command, Browser ve salt okunur GUI gözlem kanıtını kapsar. GUI collector `GUI_COLLECTOR_PHASE=phase_8_observation` ile canlı oturumdan AT-SPI pencere durumu ve portal screenshot toplar. Mouse, klavye, ekran kontrolü ve Computer Use `GUI_CONTROL_PHASE=phase_12_dependency` olarak Faz 12'de kalır. `GuiEvidenceCollector::collect_live` task_id olmadan kanıt üretmez. Kanıtsız, sahte, eski, başka göreve ait veya değiştirilmiş GUI kaydı `Verified` üretmez. Bu, Faz 8 kapanışı veya `live_verified` işareti değildir.

Rust `maraton-verification`: `in_progress`. Depoda motor, evidence modeli, dosya collector, komut collector, kural değerlendirme, kalıcı depo, audit ve Core bağlantısı vardır; faz kapanışı yapılmamıştır. Python `src/maraton/verify`: `in_progress`. Python paketi ikinci bir Verification Engine değildir; `ctypes` ile `maraton-verify-ffi` üzerinden aynı Rust motorunu çağırır. FFI çağrısı önce `maraton_verify_pin_root` ile sabitlenmiş köke kilitlidir. Sabitleme sırasında kök `MARATON_PROJECT_ROOT` ile eşleşmelidir. Pin sonrası ortam değişkeni değişse de kök değişmez. Pin yokken FFI ortam değişkeninden kök seçemez. Çağıranın keyfî `root` değeri reddedilir. Python kütüphanesi ABI sürümünü doğrular. Python model çıktısı, collector kimliği veya dış JSON ile `Verified` üretemez. Rust kütüphanesi yoksa sonuç `Error` olur ve başarı sayılmaz. Canlı araç çıktısıyla doğrulama: `live_verified` değil. Canlı senaryoda gerçek dosya hash doğrulaması `Verified` üretebildi. Gerçek `terminal.run` yürütmesinden Command Evidence ve gerçek Firefox sayfa gözleminden Browser Evidence toplanabilir. GUI Evidence canlı oturum gözleminden toplanabilir. Bu, Faz 8 kapanışı değildir. `completion_claim` ile `verified_success` aynı şey değildir. Gerçek araç sonucu bağımsız verification değildir. Exit code 0 görev başarısı değildir.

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

Kalıcı kayıtta `provenance` saklanır, ancak SQLite metni tek başına güvenilir enum'a çevrilmez. Yüklenen kayıt `Untrusted` başlar. Dosya kanıtı ancak gerçek collector scope ve SHA-256 kontrolünden sonra güven kazanır. Komut kanıtı ancak gerçek yürütme makbuzu, SHA-256 bütünlüğü, execution audit eşleşmesi ve `{root}/execution/index/maraton_execution.sqlite3` içindeki `command_execution_receipt.payload_sha256` bağıyla güven kazanır. Browser kanıtı aynı ilkeyle `browser_execution_receipt.payload_sha256` bağına bağlıdır. GUI kanıtı `{root}/evidence/index/maraton_evidence.sqlite3` içindeki `gui_observation_receipt` bağı, screenshot SHA-256 değeri, oturum kimliği, `task_id` ve gözlem zamanına bağlıdır. GUI gözlemi 300 saniyeden eskiyse reddedilir. Payload veya iç hash'ler sonradan değiştirilirse bağ kopar. Dış JSON, model çıktısı veya `ingest_stored` güvenilir Command veya Browser Evidence üretemez. Komut hiç çalıştırılmadıysa `CommandOutput` kuralı `NotImplemented` döner. Browser gözlemi yoksa `BrowserSnapshot` kuralı `NotImplemented` döner. Hash bütünlüğü bozulmuş kayıt `Failed` kalır. Şema migration'ı eski command veya browser kayıtlarını otomatik güvenilir yapmaz; payload bağı olmayan kayıt `Untrusted` kalır. Bu bağ, saldırganın hem evidence hem audit veritabanını birlikte değiştirebildiği ortamda kriptografik kimlik doğrulama sağlamaz. SHA-256 bütünlük ve bağ özetidir; iki deponun birlikte yazılabildiği ortamda kimlik doğrulama yerine geçmez.

`model`, `llm` ve `assistant` kaynakları collector kimliği güvenilir görünse bile reddedilir.

## Collector durumu

| Collector | Mevcut kod | Durum |
| --- | --- | --- |
| File Evidence Collector | ProjectScope directory FD üzerinden `openat2` ile scope içi dosya açar; `fstat`, boyut sınırı, SHA-256, symlink, magic link ve nested mount kontrolü yapar | Implemented; Unit/Integration tested; canlı hash `Verified` üretti; Accepted değil |
| Process/Command Evidence | Gateway gerçek `terminal.run` sonucundan mühürlü makbuz üretir; collector kanonik payload üretir ve SHA-256 özetini execution receipt kaydına bağlar. Yeniden yüklemede runtime bellek gerekmez; bağ ve audit kaydı doğrulanır. `ingest_stored` ve dış JSON güvenilir kanıt yapmaz; shell yok | Implemented; Unit/Integration tested; canlı Qwen + gerçek `uname` `Verified` üretti; Accepted değil. 2027-01-01 yeniden koşu: görev `23c75287-9cf0-46fa-992d-67a00e8941b9` |
| Browser Evidence | Gateway gerçek Firefox/WebDriver sayfa gözleminden mühürlü makbuz üretir. Collector kanonik payload üretir ve SHA-256 özetini `browser_execution_receipt` kaydına bağlar. Navigation, click, type veya upload tek başına sayfa kanıtı üretmez. Sayfa içeriği `untrusted` kalır | Implemented; Unit/Integration tested; canlı Firefox `browser.get_page` `Verified` üretti; Accepted değil. 2027-01-01 yeniden koşu: görev `1328e94c-67ab-4c52-a7d0-381e5bd6ebeb`, başlık `Example Domain` |
| GUI Evidence | Canlı oturumdan AT-SPI pencere listesi, odak penceresi, UI öğeleri ve PNG screenshot toplanır. Kanıt `task_id`, observation_id, oturum kimliği, zaman, içerik hash'i, screenshot hash'i ve `gui-evidence-collector` kökenine bağlanır. Mouse/klavye yoktur | Implemented; Unit tested; Integration tested; bu GNOME/Wayland makinede Live tested. Accepted değil; Faz 8 `live_verified` kapanışı yok |

`BrowserSnapshot` kuralı gerçek Browser Evidence üzerindeki gözlenen URL'yi beklenen URL ile karşılaştırır. Eşleştirme: baştaki/sondaki boşluk kırpılır, şema ve host küçük harfe çevrilir, HTTP(S) için boş path `/` kabul edilir, path/query/fragment aynen kalır. Modelin URL iddiası kanıt değildir. Browser gözlemi yoksa kural `NotImplemented` döner. Yanlış URL, başka görevin kanıtı, timeout, cancellation veya bozuk kayıt `Verified` üretmez. `GuiState` kuralı gerçek GUI Evidence üzerindeki pencere başlığını beklenen pencere ile karşılaştırır. GUI gözlemi yoksa kural `NotImplemented` döner. Yanlış pencere, eski kanıt, başka görevin kanıtı veya bozuk hash `Verified` üretmez. `CommandOutput` kuralı gerçek Command Evidence üzerinde exit code ve stdout koşullarını, `task_id` / `execution_id` bağını, hash ve provenance bütünlüğünü kontrol eder. Başka görevin kanıtı, timeout, cancellation, kesilmiş stdout veya sahte kayıt `Verified` üretmez. Komut çalıştırılmadıysa kural `NotImplemented` döner. Desteklenmeyen canlı collector `Verified` döndürmez. Dosya kanıtı için provenance yeniden doğrulaması, scope ve SHA-256 kontrolleri durur. Üretim Browser URL Policy localhost ve özel ağı engeller; testler yalnızca açık loopback iznini kullanır.

Bu belge, bu makinede yapılan Command, Browser, GUI ve collector canlı koşularını kabul matrisi ve kanıt bölümünde kaydeder. Canlı koşunun kaydı Faz 8 `live_verified` veya `accepted` kapanışı değildir. Independently verified, aynı canlı testlerin bağımsız ortamda tekrarına bağlıdır.

## Kurallar

Core, doğrulama kuralını model metninden almaz. `VerificationRule` beklenen hash, içerik, exit code veya URL gibi açık koşullar taşır. Modelin "başarılı" demesi kural değildir. Çelişkili kanıt `Verified` olmaz. Yetersiz kanıt `Verified` olmaz.

Mevcut kural türleri: `FileHash`, `CommandOutput`, `BrowserSnapshot`, `GuiState`.

## Kalıcı saklama

Kanıtlar Memory SQLite dosyasına yazılmaz. Ayrı depo:

`{root}/evidence/index/maraton_evidence.sqlite3`

Migration tablosu vardır. Memory şema sürümü 1 ve mevcut `memories` tabloları değişmez. Memory Engine `maraton_memory.sqlite3` için tek yazıcı kalır. Evidence yazıcısı yalnızca `EvidenceStore`'dur.

Şema migration'ı tek transaction içindedir. Evidence şema sürümü 2 `provenance` sütununu ekler. Şema sürümü 3 `gui_observation_receipt` tablosunu ekler. Restart sonrası kayıtlar okunabilir. Bu depo Faz 8 geliştirmesinin parçasıdır; faz tamamlanmış sayılmaz.

## Audit

Verification audit olayları mevcut kodda şunları içerir: `verification_started`, `evidence_collected`, `evidence_rejected`, `evidence_cleanup_failed`, `evidence_rollback_failed`, `hash_checked`, `verification_succeeded`, `verification_failed`, `insufficient_evidence`, `verification_error`, `verification_not_implemented`. Cleanup veya rollback başarısızlığı sessizce yutulmaz.

Kayıtlar EvidenceStore içindedir. Model bunları değiştiremez.

## Python istemcisi

Python `src/maraton/verify` karar vermez. Çağrı zinciri: Python `VerificationEngine` → `libmaraton_verify_ffi.so` `maraton_verify_pin_root` / `maraton_verify_call` → Rust `VerificationEngine`. Güvenilir kök süreçte ilk `pin_root` ile sabitlenir; sonraki `MARATON_PROJECT_ROOT` değişikliği kökü değiştirmez. `collect_file` Rust File collector'a gider. Üretim FFI `collect_command` ve `collect_browser` ayrı Gateway açıp araç çalıştırmaz; mevcut görev kanıtını okur, yoksa hata döner ve `Verified` üretmez. `test-support` derlemesi Python birim testleri için aynı Policy/Gateway hattından kanıt toplayabilir. `ingest_evidence` Python veya dış JSON'u reddeder. `verify` ve audit kayıtları Rust depoda kalır. Durumlar `Verified`, `Failed`, `InsufficientEvidence`, `NotImplemented` ve `Error` kayıpsız taşınır. `verified_success` yalnızca Rust `Verified` sonucundan gelir. Üretim FFI localhost açmaz; loopback yalnızca `test-support` derlemesi ve açık test bayrağı ile kullanılabilir. Bu istemci Faz 8 kapanışı değildir.

## Core akışı

1. Model final answer üretir.
2. Core `completion_claim=true` kaydeder.
3. Core `VerificationRequest` oluşturur. Kurallar görev üzerinde Core tarafından tutulur. Üretim CLI kuralları kullanıcının `--verify-file` / `--verify-sha256`, `--verify-command-exit` / `--verify-command-stdout`, `--verify-url` ve `--verify-window` bayraklarıyla verir. Model kural üretemez. Core dosya kanıtı, dosya araçlarıyla aynı proje kökünden toplanır. `terminal.run` gerçekten handler çalıştırdıysa Core Gateway makbuzundan komut kanıtı toplar. Gerçek sayfa gözlem aracı handler çalıştırdıysa Core Gateway makbuzundan browser kanıtı toplar. `GuiState` kuralı varsa Core doğrulama anında salt okunur GUI gözlemi toplar.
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

Faz 9 kod/test kabulü tamamlandı ve canlı Qwen araç yürütmesi denendi; faz `live_verified` kapanışı yapılmadı. Faz 10 yapılandırılmış terminal komutu çalıştırabilir; canlı testte proje dosya araçları kullanıldı, bütün terminal/host komutları canlı doğrulanmadı. Faz 11 Firefox aracı çalıştırabilir; gerçek Firefox + Qwen canlı döngü denendi. Bunlar Verification Engine'i tamamlamaz. `ExecutionResult` ile `VerificationResult` ayrıdır. Command Evidence yalnızca MARATON yürütme hattından üretilir; model veya dış JSON bu kanıtı mint edemez. Browser Evidence yalnızca gerçek MARATON Browser Runtime gözleminden üretilir; model URL'si, dış JSON veya `ingest_stored` güvenilir Browser Evidence mint edemez. Browser gözlemi yoksa `BrowserSnapshot` kuralı `NotImplemented` döner. Browser screenshot veya DOM çıktısı makbuz, audit bağı ve provenance olmadan kanıt sayılmaz. Exit code 0 veya browser `Succeeded` görev başarısı değildir. GUI Evidence Collector salt okunur gözlem yapar; GUI kontrolü Faz 12'de kalır. Tool çıktısı tek başına `Verified` veya `verified_success` üretmez. Faz 8 tamamlanmış değildir. Faz 12 henüz başlatılmadı.

## GUI kanıt formatı

Güvenilir GUI kanıtı şu alanları taşır:

- `task_id`
- `observation_id`
- `session_id_hash`
- `collected_at`
- `focused_window`
- `windows`
- `ui_elements`
- `screenshot_ref`
- `screenshot_hash`
- `content_hash`
- `collector_id=gui-evidence-collector`
- `provenance=gui-collector`

Üretim yolunda kalıcı screenshot `collector://gui/{observation_id}/screenshot.png` referansıyla ayrı UID collector deposundadır. Collector socket derlenmiş varsayılan, tracked config, host runtime config veya ortam değişkeninden gelir; `MARATON_GUI_COLLECTOR_SOCKET` tek kaynak değildir. Aynı-UID yerel yol yalnızca `test-support` altındadır ve screenshot `{root}/evidence/gui/{observation_id}/screenshot.png` altında tutulur. Model, Python JSON veya `ingest_stored` bu kaydı üretemez.

GUI Evidence Collector ayrı UID daemon (`maraton-gui-collector`) olarak çalışır; oturum UID'sinde `maraton-gui-portal-broker` daemon'ı AT-SPI ve portal screenshot çağrısını anonim `memfd` descriptor'larıyla (`0600`) yapar. Yapılandırma öncelik sırası (düşükten yükseğe): derlenmiş varsayılanlar → tracked `config/maraton.toml` `[gui]` (override: `MARATON_APP_CONFIG`) → repository dışı `${XDG_CONFIG_HOME:-$HOME/.config}/maraton/gui-runtime.toml` (`0600`, dizin `0700`, override: `MARATON_GUI_RUNTIME_CONFIG`) → ortam değişkeni override'ları. `MARATON_APP_CONFIG` açık ve boş değilse üretim açılışı proje kökündeki `config/maraton.toml` dosyasından önce bu override'ı kullanır; açıkça belirtilmiş ama bulunamayan veya bozuk dosya sessiz fallback üretmez. Tracked `config/maraton.toml` içinde sabit host UID tutulmaz. Eksik UID tahmin edilmez; collector veya broker yoksa, UID eksikse veya broker bağlantısı başarısızsa `collect_gui` fail-closed reddeder. Broker yapılandırılmış üretim yolunda `collect_gui` ve `evaluate_gui_rule` Core sürecinin yerel GUI oturum değişkenlerine önkoşul olarak bağlanmaz; oturum varlığı broker `health()` ile belirlenir. Broker gözleminde `health()` yanıtındaki `session_id_hash` doğrulanır ve `capture_observation()` ile `revalidate_gui_evidence()` sırasında karşılaştırılır; Core ortam değişkenlerinden yeniden hesaplanan hash'e bağlı kalınmaz. Host runtime config yazımı `.gui-runtime.lock` (`0600`) process kilidi altında atomik yapılır. Aynı-UID yerel depolama yalnızca `test-support` altındaki açık `allow_insecure_local_gui_storage_for_tests()` çağrısıyla, yerel helper yalnızca `allow_local_gui_helper_for_tests()` ile kullanılabilir. Broker yolu disk üzerinde yerel `evidence/gui` dizini oluşturmaz. Test-support yerel helper yolunda geçici observation dizini helper için açılır, PNG alındıktan sonra temizlenir ve kalıcı kopya collector yapılandırılmışsa ayrı UID deposunda (`collector://gui/{observation_id}/screenshot.png`) saklanır. Receipt ve evidence kaydı, audit yazımı aynıdır. Herhangi bir adım başarısızsa o observation'ın geçici dosyaları ve remote collector kaydı geri alınır; cleanup veya rollback hatası `Verified` üretmez. Evidence yazıldıktan sonra audit başarısız olursa receipt ve evidence rollback edilir. Rollback ve cleanup hatalarının ikisi de döndürülür.

GUI dosya güvenliği Linux'a özgüdür. Üretim collect uzak collector deposunu kullanır; oturum UID'si `/var/lib/maraton-gui-collector` dizinini okuyamaz. Aşağıdaki yerel observation dizini kuralları collector'ın kendi deposu ve `test-support` yerel yolu içindir. Collector her observation için çalışma dizinini `mkdirat` ile exclusive oluşturur. Dizin normal directory olmalı, mevcut süreç UID'sine ait olmalı ve izni `0700` olmalıdır. Symlink dizin reddedilir. Önceden var olan observation dizininin üzerine yazılmaz. `mkdirat` sonrası açma, izin veya doğrulama başarısız olursa yarım dizin temizlenmeye çalışılır; temizlik de başarısızsa hata birleşik döner. Yerel/test yolunda üst `evidence/gui` dizini de aynı UID'ye aittir ve `0700` tutulur. Collector `SO_PEERCRED` allowlist'i boşsa daemon başlamaz ve bağlantı fail-closed reddedilir.

Capture `{observation_id}/capture.png` dosyasını collector `O_CREAT|O_EXCL|O_NOFOLLOW` ve `0600` ile kendi file descriptor'ı üzerinden oluşturur. Helper `/usr/bin/python3` ile `/proc/self/fd/N` üzerinden bu açık descriptor'a yazar; capture yolunu oluşturmaz, observation dizinine path ile girmez, `mkdir` yapmaz, capture dosyasını path üzerinden silmez ve portal kaynağını silmez. Helper JSON çıktısı `screenshot_name=capture.png` taşır; path kabul edilmez. Helper descriptor'ın düzenli dosya, sahip UID ve `0600` olduğunu doğrular. Regular capture için `nlink == 1` gerekir. Anonim `memfd` capture Linux'ta `nlink == 0` taşır; bu değer yalnızca `/proc/self/fd` hedefi `/memfd:` ile başlıyorsa kabul edilir. Silinmiş regular file `nlink == 0` olsa da reddedilir. Broker `memfd` yolunda helper kapandıktan sonra capture `F_SEAL_WRITE`, `F_SEAL_GROW`, `F_SEAL_SHRINK` ve `F_SEAL_SEAL` ile mühürlenir; okuyucu `F_GET_SEALS` ile bu kümeyi doğrular. Child başladıktan sonra descriptor'a yeniden `FD_CLOEXEC` konur. Kalıcı screenshot aynı exclusive/no-follow yolla `screenshot.png` olarak yazılır. Symlink takip edilmez; var olan dosyanın üzerine yazılmaz. Portal screenshot çağrısı aynı UID için `O_NOFOLLOW` ile açılan `0600` kilit dosyası ve `fcntl.flock` ile serileştirilir; eşzamanlı `xdg-desktop-portal` istekleri birbirinin yanıtını düşürmez.

Linux `unlinkat()` açık file descriptor'a bağlı inode'u doğrudan silmez. `fstatat()` ardından `unlinkat()` atomik inode karşılaştırması sağlamaz. Temizlik, dosyayı `O_NOFOLLOW` ile açıp inode kimliğini aldıktan sonra adın hâlâ o inode olduğunu kontrol eder; ad değişmişse replacement silinmez. Kontrol ile `unlinkat` arasındaki yarış aynı UID için kapanmaz. Bu yarış üretim GUI evidence yolunu kapatmaz: üretim `collect_gui` uzak collector kullanır, aynı-UID yerel depolama yalnızca `test-support` altındadır ve üretim kodu yerel temizleme yoluna düşmez. Risk kabul matrisinde açık kalır; ileride aynı-UID yerel depolama açılırsa yeniden güvenlik maddesi olarak ele alınır. Observation tamamlanınca başarılı screenshot korunur. Koleksiyon başarısız olunca yalnızca o observation dizinindeki bilinen adlar temizlenir; başka observation'ın dosyasına dokunulmaz. Dizin kimliği değişmiş veya symlink haline gelmişse temizlik reddedilir. Drop temizliği sessiz yutulmaz. Restart'ta Engine, kayıp screenshot, leftover capture/helper, receipt'siz dizin ve dosyasız receipt kayıtlarını orphan listesine alır; otomatik silmez.

Yaşam döngüsü: screenshot hash, observation ID, task ID ve receipt bağı `revalidate_gui_evidence` içinde yeniden okunur. Screenshot yazılıp DB transaction başarısız olursa collect hata döner ve workspace temizliği denenir. DB kaydı yazılıp screenshot silinir veya değişirse doğrulama `Failed` olur. Rollback yalnızca ilgili observation receipt/evidence kaydını ve o workspace'i hedefler.

Test edilen özellikler: exclusive dizin, preexisting dizin/dosya/symlink korunması, helper'ın path oluşturma/silme yapmaması, portal kaynağının silinmemesi, descriptor ve `memfd` yazımı, anonim `memfd` için `nlink == 0` kabulü, silinmiş regular file `nlink == 0` reddi, mühürsüz/eksik mühürlü `memfd` reddi, seal sonrası içerik değişmezliği, kilit symlink/izin reddi, collector yokken ve broker yokken üretim fail-closed reddi, portal broker IPC (`SO_PEERCRED` UID doğrulaması, yetkisiz UID bağlantısında Security çerçevesi ve kapanışın kabul/işleme olaylarıyla gözlenmesi, gecikmeli yetkisiz istemcide Security çerçevesinin kapanıştan önce okunması, tutulan yetkisiz bağlantının sonraki istemciyi bekletmemesi ve sıfır yerel workspace), collect sonrası broker kapanınca eski GUI kanıtının yeniden doğrulanmaması, broker yapılandırılmamış üretim yolunda yerel helper fallback reddi, eşzamanlı observation, başarısız observation'ın diğer screenshot'ı silmemesi, audit/rollback görünürlüğü, cleanup hatasında `Verified` üretilmemesi, restart orphan tespiti, aynı UID saldırgan sürecinin yerel test dosyasını değiştirebildiğinin gösterilmesi, ayrı UID collector IPC'si (gecikmeli yetkisiz istemcide Security çerçevesinin kapanıştan önce okunması ve tutulan yetkisiz bağlantının sonraki istemciyi bekletmemesi) ve kurulum sonrası host UID'nin collector deposuna doğrudan erişememesi. Canlı `gui_live` testleri kurulu ayrı UID collector ile yerel helper yolunu, test sürecinin başlattığı broker + `memfd` yolunu, kurulu `systemd --user` broker servisini, broker durunca yeni collect fail-closed davranışını ve broker durunca önceki kanıtın yeniden doğrulanmamasını ayrı raporlar. Atlanmış canlı test başarılı sayılmaz.

Kalan sınırlar: User namespace içindeki sahte UID host izolasyonu sayılmaz. XFCE/X11 nested oturumda AT-SPI penceresi görüldü; `xdg-desktop-portal` Screenshot arayüzü yoktu ve gözlem fail-closed kaldı. KDE ve wlroots bu makinede test edilmedi; destek iddiası yoktur. Aynı-UID `fstatat`/`unlinkat` yarışı yerel/test yolunda kapanmaz; üretim yolu uzak collector kullandığı için bu sınır Faz 8 kabulünü tek başına engellemez, belgelenmiş artık risk olarak durur. Bu makinedeki canlı koşular bağımsız kabul değildir. Faz 8 bu yüzden otomatik olarak `accepted` veya `live_verified` yapılmaz.

CLI testleri üretim `config/models.toml` içindeki `http://127.0.0.1:8080/v1` uç noktasını değiştirmez. Test ikilisi geçici loopback porta bağlanır ve `MARATON_MODELS_CONFIG` ile ayrı bir models.toml yükler. Bu ortam değişkeni yoksa Core üretim dosyasını okur. Override yine loopback, `Qwen3.5-9B` ve `llama-cpp` kilidine tabidir.

## GUI canlı kabul senaryoları

Bu senaryolar canlı kabul içindir. Birim testinin geçmesi canlı kabul değildir. Faz 8 bu senaryolar çalıştı diye `live_verified` veya `accepted` işaretlenmez.

1. GUI oturumu yokken `collect_gui` başarısız olur ve `GuiState` `Verified` üretmez.
2. Canlı oturumda `collect_gui` gerçek pencere listesi ve PNG screenshot üretir; receipt, hash ve `task_id` bağlanır.
3. `--verify-window` ile gözlenen pencere eşleşirse Verification Engine `Verified` üretebilir; model iddiası yetmez.
4. Yanlış pencere `Failed` üretir.
5. Eski, başka göreve yazılmış, hash'i bozulmuş veya model kaynaklı kayıt `Verified` üretmez. Bu madde birim/bütünleşme testleriyle ve bu makinedeki canlı kanıt kopyası reddiyle kayıtlıdır. Bu kayıt bağımsız tekrar veya Accepted değildir.
6. Mouse, klavye veya Computer Use bu senaryolarda çalıştırılmaz.

Birim ve bütünleşme testleri GUI oturumu gerektirmez. Varsayılan `cargo test` canlı GUI collector testini çalıştırmaz; test raporu bunu `ignored` / `SKIPPED` olarak ayırır. Canlı GNOME/Wayland doğrulaması ayrı komutla yapılır:

```bash
MARATON_GUI_LIVE=1 MARATON_GUI_SYSTEMD_LIVE=1 \
MARATON_GUI_COLLECTOR_SOCKET=/run/maraton-gui-collector/collector.sock \
MARATON_GUI_COLLECTOR_UID=$(id -u maraton-collector) \
cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture
```

Bu komut yedi canlı senaryoyu çalıştırır: yerel yardımcı gözlem, test sürecinin başlattığı broker + `memfd`, kurulu systemd broker, paralel gözlem, eksik broker fail-closed, kurulu broker durunca yeni collect fail-closed ve kurulu broker durunca önceki kanıtın yeniden doğrulanamaması. `MARATON_GUI_SYSTEMD_LIVE` veya collector ortamı yoksa ilgili test `UNVERIFIED` kalır; atlanmış canlı test geçmiş sayılmaz.

Core sürecinde `DISPLAY` ve `WAYLAND_DISPLAY` yokken broker oturumu varsa üretim `collect_gui` broker `health()` ile devam eder. Broker kapalıysa aynı koşulda fail-closed kalır. Bu testler `DISPLAY` ve `WAYLAND_DISPLAY` temizlenmeden başarılı sayılamaz:

```bash
env -u DISPLAY -u WAYLAND_DISPLAY MARATON_GUI_NO_SESSION=1 cargo test -p maraton-verification --test gui_no_session --offline -- --ignored --nocapture
```

Kurulu systemd kullanıcı servisi ayrı komutla doğrulanır. Servis yoksa test `UNVERIFIED` kalır ve başarılı sayılmaz:

```bash
MARATON_GUI_SYSTEMD_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture live_systemd
```

Ayrı UID collector kuruluysa canlı test öncesi oturumda `maraton-collector` grubu görünmeli ve şu ortam ayarlanmalıdır:

```bash
export MARATON_GUI_COLLECTOR_SOCKET=/run/maraton-gui-collector/collector.sock
export MARATON_GUI_COLLECTOR_UID=$(id -u maraton-collector)
```

Oturum varken collector hatası bu canlı testi düşürür. GUI oturumu yokken canlı test başarılı sayılamaz ve atlanmış canlı test, geçmiş birim testi değildir. Fake observer testi canlı test sayılmaz. Screenshot içeriği loglanmaz. Bu ayrım Faz 8'i `accepted` veya `live_verified` yapmaz.

## Masaüstü ortamları

Bu depodaki canlı GUI gözlemi GNOME/Wayland üzerinde AT-SPI ve `xdg-desktop-portal` Screenshot ile denendi. Gerekli bağımlılıklar: çalışan grafik oturumu (`WAYLAND_DISPLAY` veya `DISPLAY`), oturum D-Bus, AT-SPI, `python3-gi`, portal Screenshot. gnome-shell dahili Screenshot API veya `xwd` bu yolda kullanılmaz.

Bu makinede GNOME koltuğuna dokunmadan Xvfb üzerinde nested XFCE/X11 oturumu açıldı. AT-SPI, erişilebilir zenity penceresini gördü. Nested portalda `org.freedesktop.portal.Screenshot` yoktu; gtk portal bu arayüzü yayınlamaz ve `xdg-desktop-portal-xapp` kurulu değildir. Helper JSON fail-closed döndü; `Verified` üretilmedi. Bu deneme XFCE desteği veya `live_verified` değildir. KDE ve wlroots bu makinede test edilmedi. Destek iddiası ancak o ortamda gerçek gözlem ve PNG screenshot alındıktan sonra yazılır.

## Faz 8 kabul matrisi

Durumlar ayrıdır: Implemented, Unit tested, Integration tested, Live tested, Independently verified, Accepted. Independently verified ve Accepted bu belgede işaretlenmez. Faz 8 `live_verified` değildir.

Bu makinedeki son koşu kanıtı: `maraton-verification` crate temiz ortamda iki kez geçti; canlı collector ortam değişkenleri varken de geçti; workspace geçti; `gui_config` 14/14; `gui_evidence` 68/68; `gui_live --ignored` 7/7 iki kez; `gui_no_session --ignored` 2/2 iki kez; `collector_ipc --ignored` 1/1 iki kez. Host `gui-runtime.toml` SHA-256 `fc14da9dfc5f826d0d124b3b29b6c7ab6799e5fbc8cbb99986fb2893f129924a` değişmedi. Collector ve broker servisleri test sonrası `active` kaldı.

2027-01-01 kabul kanıtı, `b1242061268f1c3c183383f09e6fa7261d178852` üzerinde, üretim kodu değiştirilmeden toplandı. Bu kayıtlar bu makinedeki canlı koşulardır; bağımsız inceleme aynı komutları kendi root ortamında ve kendi GNOME oturumunda tekrarlamadan Independently verified sayılmaz.

Root lock sahipliği: `pkexec --disable-internal-agent /usr/bin/env HOME=/tmp PYTHONPATH=/home/gokhan/.local/lib/python3.14/site-packages /usr/bin/python3 -m pytest /home/gokhan/Maraton/tests/unit/test_gui_runtime_config.py::test_updater_rejects_wrong_lock_owner -vv --tb=short` çalıştı. Aynı root oturumunda `os.geteuid()` `0` ölçüldü. Sonuç `1 passed in 0.08s`, çıkış kodu `0`. Test `tests/unit/` altındadır; `tmp_path` üzerinde updater kilit sahibi kontrolünü doğrular. Root gereksinimi `os.chown` içindir; testin birim testi sınıflandırmasını değiştirmez. Non-root skip bu koşuda kullanılmadı.

Kurulu collector daemon: süreç `/usr/local/bin/maraton-gui-collector --socket /run/maraton-gui-collector/collector.sock --storage-dir /var/lib/maraton-gui-collector --allow-uid 1000 --socket-mode 0660`, PID `1836`. Socket `0660 maraton-collector:maraton-collector`. UID 1000 health: `{"status":"health","protocol_version":1,"collector_uid":994,"observations_count":16}`. UID 0 bağlandı ve `{"status":"error","code":"security","message":"yetkisiz istemci UID: 0"}` aldı. UID 994 bağlandı ve `yetkisiz istemci UID: 994` aldı. UID 65534 `Permission denied` ile soket izninde durdu. Problardan sonra UID 1000 health yeniden başarılıydı.

Command + Qwen: `maraton --goal 'uname komutunu terminal.run ile çalıştır. Komut çıktısını söyle.' --permission observe --verify-command-exit 0 --verify-command-stdout Linux`. Görev `23c75287-9cf0-46fa-992d-67a00e8941b9`. `terminal.run` `exit_code=0`, `stdout="Linux\n"`. `verification_status=Verified`, `verified_success=true`. Süre `6.51s`, çıkış kodu `0`.

Browser + Qwen: `maraton --goal 'Firefox ile https://example.com sayfasını aç. browser.get_page ile sayfayı oku ve başlığı söyle.' --permission observe --verify-url https://example.com`. Görev `1328e94c-67ab-4c52-a7d0-381e5bd6ebeb`. `browser.launch`, `browser.navigate` ve `browser.get_page` çalıştı. Gözlenen URL `https://example.com/`, başlık `Example Domain`, içerik `untrusted=true`. `verification_status=Verified`, `verified_success=true`. Süre `14.28s`, çıkış kodu `0`.

Aynı-UID unlink yarışı: `unlink_if_owned` `fstatat` ardından `unlinkat` çağırır; Linux bu iki adımı atomik yapmaz. Birim testi `shared_dir_fstatat_unlinkat_can_delete_replaced_entry` paylaşılan dizinde replacement silinebileceğini gösterir. Kabul kararı: üretim GUI evidence yolu uzak collector kullanır; yerel güvensiz depolama yalnızca `test-support` içindedir; üretim kodu yerel temizleme yoluna düşmez; `/var/lib/maraton-gui-collector` oturum UID'sine kapalıdır. Bu sınır Faz 8 kabulünü tek başına engellemez. Kalan risk: aynı-UID yerel depolama yeniden açılırsa yarış açık güvenlik maddesi olarak kalır.

KDE / wlroots: bu makinede test edilmedi. Destek iddiası yoktur.

| Kriter | Dosya / test | Komut | Implemented | Unit | Integration | Live | Independently verified | Accepted | Açık risk |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bağımsız Rust Verification Engine | `engine.rs`; `matching_file_hash_is_verified` | `cargo test -p maraton-verification --offline` | evet | evet | evet | evet, gerçek dosya | hayır | hayır | kaynak incelemesi var; testler bağımsız ortamda tekrarlanmadı |
| Command Evidence, canlı Qwen + `uname` | Core CLI; `--verify-command-exit` / `--verify-command-stdout` | `maraton --goal ... --verify-command-exit 0 --verify-command-stdout Linux` | evet | evet | evet | evet, görev `23c75287-9cf0-46fa-992d-67a00e8941b9`, `Verified`, `6.51s` | hayır | hayır | bu makine koşusu; bağımsız tekrar yok |
| Browser Evidence, canlı Qwen + `example.com` | Core CLI; `--verify-url` | `maraton --goal ... --verify-url https://example.com` | evet | evet | evet | evet, görev `1328e94c-67ab-4c52-a7d0-381e5bd6ebeb`, başlık `Example Domain`, `Verified`, `14.28s` | hayır | hayır | bu makine koşusu; bağımsız tekrar yok |
| File collector, SHA-256, sonradan değişiklik | `collectors.rs`, `engine.rs`; `changed_file_after_collect_cannot_verify` | aynı crate komutu | evet | evet | evet | evet | hayır | hayır | — |
| Hash yeniden hesaplama ve bozuk kanıt reddi | `security.rs`; `tampered_hash_breaks_integrity` | aynı crate komutu | evet | evet | evet | kısmen | hayır | hayır | canlı tamper tüm collector türlerinde yok |
| Kanıt-task bağının korunması | `security.rs`; `wrong_task_id_evidence_is_not_used` | aynı crate komutu | evet | evet | evet | hayır | hayır | hayır | — |
| Provenance: dış çağıran Verified üretemez | `security.rs`; `fake_provenance_cannot_produce_verified` | aynı crate komutu | evet | evet | evet | hayır | hayır | hayır | — |
| Model `Verified` / `verified_success` belirleyemez | `maraton-core` `verification.rs`; `completion_claim_does_not_set_verified_success` | `cargo test --workspace --offline` | evet | evet | evet | evet | hayır | hayır | — |
| Completed ile verified_success ayrımı | Core verification testleri | workspace komutu | evet | evet | evet | evet | hayır | hayır | — |
| Eksik/çelişkili kanıt fail-closed | `security.rs`; `empty_evidence_cannot_verify`, `conflicting_file_hashes_do_not_verify` | crate komutu | evet | evet | evet | evet | hayır | hayır | — |
| Eski / başka görev GUI kanıtı reddi | `gui_evidence.rs`; `stale_gui_evidence_cannot_verify`, `gui_evidence_from_another_task_is_rejected` | crate komutu | evet | evet | evet | hayır | hayır | hayır | canlı Qwen CLI reddi yok; birim/bütünleşme kaydı var |
| GUI collector yokken fail-closed | `gui_evidence.rs`; `collect_gui_fails_closed_without_separate_uid_collector` | crate komutu | evet | evet | evet | hayır | hayır | hayır | — |
| GUI broker yokken fail-closed | `gui_live.rs`; `live_production_fails_closed_when_broker_is_down` | canlı `gui_live` komutu | evet | evet | evet | evet, eksik socket yolu | hayır | hayır | — |
| Broker sağlık ve UID kontrolü | `portal_broker.rs`, `gui_live.rs`; `live_systemd_portal_broker_collects_via_separate_uid_collector` | canlı `gui_live` komutu | evet | evet | evet | evet, broker_uid=1000 collector_uid=994 | hayır | hayır | — |
| Broker durunca önceki kanıt yeniden doğrulanamaz | `gui_live.rs`; `live_installed_broker_stop_rejects_previously_collected_evidence` | canlı `gui_live` komutu | evet | hayır | evet | evet | hayır | hayır | systemd stop testi servisi geçici durdurur, sonra geri açar |
| Core GUI değişkeni yokken broker oturumu | `gui_no_session.rs`; `live_core_without_gui_env_uses_broker_session` | `gui_no_session` canlı komutu | evet | hayır | evet | evet | hayır | hayır | — |
| Üretim runtime config önceliği ve host izolasyonu | `gui_config.rs`; 14 test | `cargo test -p maraton-verification --test gui_config --offline` | evet | evet | evet | evet, host dosya hash'i sabit | hayır | hayır | — |
| Yerel helper üretim yolunu atlayamaz | `portal_broker.rs`; `production_without_broker_does_not_fall_back_to_local_helper` | crate komutu | evet | evet | evet | evet | hayır | hayır | — |
| Ayrı UID collector IPC ve depo erişim reddi | `collector_ipc.rs`; `installed_separate_uid_collector_blocks_same_uid_host_access` | canlı collector_ipc `--ignored` | evet | evet | evet | evet | hayır | hayır | — |
| Yetkisiz UID reddi | kurulu `maraton-gui-collector`; `collector_ipc.rs` `SO_PEERCRED` | kurulu sokete UID 1000/0/994/65534 health/connect | evet | evet | evet | evet, UID 1000 health; UID 0 ve 994 `yetkisiz istemci UID`; UID 65534 soket izni | hayır | hayır | bu makine koşusu; bağımsız tekrar yok |
| Path traversal, symlink, TOCTOU | `security.rs`, `gui_evidence.rs`, `collectors.rs`; `shared_dir_fstatat_unlinkat_can_delete_replaced_entry` | crate komutu | evet | evet | evet | kısmen | hayır | hayır | aynı-UID unlink yarışı yerel/test yolunda kapanmaz; üretim uzak collector kullanır |
| Eşzamanlı evidence ve temizlik izolasyonu | `gui_evidence.rs`; `concurrent_gui_collectors_keep_distinct_screenshot_hashes` | crate komutu | evet | evet | evet | evet, `live_three_parallel_broker_observations_are_serialized` | hayır | hayır | — |
| Root lock sahipliği | `tests/unit/test_gui_runtime_config.py`; `test_updater_rejects_wrong_lock_owner` | `pkexec` + pytest; EUID 0 | evet | evet | evet | evet, EUID 0, `1 passed in 0.08s`, çıkış 0 | hayır | hayır | bağımsız root tekrarı yok; non-root pytest skip durur |
| Computer Use / mouse / klavye | Faz 12 | çalıştırılmadı | Faz 12 | — | — | çalıştırılmadı | hayır | hayır | Faz 12 başlatılmadı |
| GNOME/Wayland dışı masaüstü | belgelendi | nested XFCE denemesi | belgelendi | hayır | hayır | XFCE/X11 nested: Screenshot portal yok, fail-closed. KDE/wlroots test edilmedi | hayır | hayır | KDE/wlroots destek iddiası yok |
