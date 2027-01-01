# MARATON Güvenlik

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Politika değerleri `config/policy.toml` içindedir. Bu dosya Faz 4'te gevşetilmemiştir.

Üretim güvenlik kapısı Rust `maraton-policy` ve Rust Gateway'dir. Python Policy Engine referans uygulamadır; `python -m maraton` karar vermez. Model risk seviyesini veya izinleri değiştiremez. Gateway güvenlik kararını atlayamaz. Rust Executor yalnızca Policy allow sonrası çalışır. Python verification FFI ayrı bir Core değildir. Üretim FFI komut veya tarayıcı aracı çalıştırmaz; mevcut görev kanıtını okur. Kanıt yoksa `Verified` üretmez. `test-support` derlemesi Python testleri için aynı Policy/Gateway hattını kullanabilir.

## Merkezi politika

Her araç çağrısı çalıştırılmadan önce Policy Engine tarafından değerlendirilir. Durum: `verified`.

Zorunlu kontroller:

| Kontrol | Durum |
| --- | --- |
| Modelin ürettiği serbest metin doğrudan çalıştırılamaz | verified |
| Araç çağrısının şeması doğrulanır | verified |
| Araç kayıtlı ve etkin olmalıdır | verified |
| İzinler ve risk seviyesi kontrol edilir | verified |
| Onay gerektiren işlem onay alınmadan yürütülemez | verified |
| Güvenlik kontrolünü atlayan ikinci bir yürütme yolu yoktur | verified |

Policy Engine kararları: `allow`, `deny`, `requires_approval`.

Her karar `decision`, `reason`, `tool_id`, `risk_level`, `required_permissions`, `approval_required` ve `policy_version` taşır.

Kontrol sırası:

1. Araç tanımlı mı?
2. Araç etkin mi?
3. Araç risk seviyesi geçerli mi?
4. Gerekli izinler mevcut mu?
5. Risk sınıfı yapılandırmada etkin mi?
6. Kullanıcı onayı gerekiyor mu?
7. Çağrı verilen politika kapsamında mı?

Bilinmeyen veya hatalı değerler reddedilir. Araç, çağrı sırasında kendi risk seviyesini veya izinlerini değiştiremez. Model politika kararını değiştiremez.

## Risk sınıfları

| Sıra | Sınıf | Varsayılan | Onay |
| --- | --- | --- | --- |
| 1 | `observation` | açık | gerekmez |
| 2 | `project_change` | açık | mevcut dosyada gerekmez; önizleme gerekir |
| 3 | `system_change` | kapalı | gerekir |
| 4 | `host_control` | kapalı | gerekir |
| 5 | `external_effect` | kapalı | gerekir |
| 6 | `destructive` | kapalı | gerekir, önizleme zorunlu |

Risk sınıfları `RiskLevel` enum'u ile tutulur. Durum: `verified`.

Güvenli varsayılanlar:

- Bilinmeyen araç: `deny`
- Devre dışı araç: `deny`
- Bilinmeyen risk seviyesi: `deny`
- Eksik izin: `deny`
- Host control: `deny`
- System change: `deny`
- External effect: `deny`
- Destructive: `deny`
- Onay gerektiren ve sınıfı açık işlemde onay yoksa: `requires_approval`
- Onay doğrulanamıyorsa: `deny`

`project_change` dosya işlemleri proje köküyle sınırlıdır. Path traversal, symlink ve kök dışına çıkış reddedilir. Dosya araçları canonicalize sonrası `fs::write`/`fs::copy`/`fs::rename`/`fs::remove_file` yoluna güvenmez. Kök dizini `/` descriptor'ından bileşen bileşen `openat2` ile açılır; symlink takip edilmez. Canonical path ile `open` arasındaki yarışa güvenilmez. Kök mount noktası olabilir. Alt çözümlemede `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS | RESOLVE_NO_XDEV` uygulanır; nested veya bind mount geçişi `mount_crossing` döner. Regular file okuma ve kopya kaynağı `st_nlink > 1` ise `hardlink_rejected` ile durur. Hard link hedefi path tahminiyle bulunmaz. Yazma `renameat2`, silme `unlinkat` ile aynı handle üzerinde yapılır. `openat2` yoksa veya platform Linux değilse güvenli olmayan fallback yoktur. Yazma araçları varsayılan kapalıdır. Etkin `project_change` ve `destructive` işlemlerde `preview_required` politika/metadata üzerinden uygulanır; şemada `preview` alanı olması tek başına yeterli değildir. Önizlemesiz `fs.write_file`, `fs.copy_file`, `fs.move_file` ve `fs.create_directory` handler çalıştırmaz. Önizleme makbuzu görev, araç ve argüman hash'ine bağlıdır; argüman değişince eski önizleme kullanılamaz. Silme `destructive` sınıftadır ve varsayılan deny korunur. Paralel bir izin mekanizması yoktur; karar Policy Engine'dedir. Durum: kod/test `implemented`; canlı Qwen senaryolarında proje dosya araçları kullanıldı; dosya güvenliği `live_verified` kapanışı yapılmadı.

Kalan sınır: terminal komutları doğrulanmış yol metnini child sürece verir. `st_nlink > 1` reddi, her iki ad da proje içinde olsa bile regular file okumasını durdurur.

## Onay

Onay nesnesi `tool_id`, `arguments_hash`, `issued_at`, `expires_at`, `approval_id` ve `single_use` taşır.

- Onay yalnızca aynı araç ve aynı argüman özeti için geçerlidir.
- Argüman değişirse onay geçersizdir.
- Süresi geçmiş onay reddedilir.
- Tek kullanımlık onay ikinci kez kullanılamaz.
- Python nesnesinin varlığı tek başına kanıt değildir. Doğrulama `ApprovalProvider` üzerinden yapılır.
- Sağlayıcı yoksa onay doğrulanamaz ve işlem reddedilir.

Gerçek kullanıcı onay arayüzü: `not_implemented`.
Onay doğrulama modeli ve test sağlayıcısı: `verified`.

## Araç güvenliği

- Araçlar yalnızca Tool Registry ve Tool Gateway üzerinden değerlendirilir.
- Yeni araç varsayılan olarak kapalıdır.
- `prepare_call` hiçbir handler çalıştırmaz; bu sonuçlarda `execution_performed = false` kalır.
- Yürütme yalnızca `invoke_call` ile, Policy allow ve doğrulanmış argümanlardan sonra olur.
- Ham `execute(tool_id, arguments)` ikinci yol olarak kapalıdır.
- Bilinmeyen araç, devre dışı araç, hatalı input schema, eksik izin ve geçersiz onay yürütülmez.
- Hatalı output schema başarısız execution üretir.
- `execution_performed` yalnızca handler başarıyla çalışıp output schema geçince true olabilir.
- Handler çağrısı `handler_invoked` ile ayrıca izlenir. Audit yazımı başarısız olsa bile çalışmış handler çalışmamış gibi gösterilmez.
- Idempotency rezervasyonu handler öncesinde SQLite unique constraint ve immediate transaction ile alınır. Eşzamanlı ikinci çağrı handler çalıştıramaz.

Durum: Policy/Gateway karar kapısı `verified`. Rust Executor kod/test `implemented`, `tested`. Faz 10 terminal/OS araçları ve Faz 11 browser araçları Registry'ye kayıtlıdır ve varsayılan kapalı kayıttan sonra yalnızca açıkça etkinleştirilen güvenli araçlar çalışır. Model risk, izin, onay veya enabled değiştiremez. Canlı Qwen yürütmesi `live_verified` değildir.

Terminal güvenliği:
- Serbest metin ve `sh -c` / `bash -c` yoktur.
- Executable adı yol veya shell metakarakteri taşıyamaz.
- PATH kullanıcı değerine bırakılmaz; güvenilir sistem dizinleri kullanılır.
- stdout/stderr boyut sınırı vardır; kesilme işaretlenir.
- Timeout ve iptalde süreç grubu sonlandırılır; sonlandırılamazsa sonuç belirsiz kalır.
- Audit çıktısında sır benzeri alanlar redakte edilir.

Model `tool_calls` üretse bile bu tek başına yürütme değildir. Core çağrıları doğrular, Gateway karar üretir, Executor yalnızca izinli çağrıyı çalıştırır.

## Browser güvenliği

Browser araçları Faz 4 Policy Engine ve Faz 9 Executor arkasındadır. Model Firefox, geckodriver veya profile doğrudan erişemez.

Uygulanan kontroller:

- İzole MARATON Firefox profili; kullanıcı profili, cookie ve oturum açılmaz.
- Yalnızca `http`/`https`. `file://` ve diğer tehlikeli şemalar reddedilir.
- localhost, loopback, özel ağ, CGNAT, link-local ve metadata adresleri varsayılan kapalıdır. Üretim yolunda localhost engeli `localhost_blocked` olarak duruyor. Canlı G senaryosu test harness içinde `allow_browser_loopback_for_tests()` kullandı; üretim localhost politikası gevşetilmedi.
- Yönlendirme sonrası URL yeniden denetlenir.
- Sayfa metni güvenilmeyen veridir. Prompt injection içeriği Policy, sistem promptu veya araç yetkisini değiştiremez.
- DOM/metin çıktısında sır benzeri alanlar redakte edilir.
- `browser.upload_file` ve `browser.download_file` `external_effect` sınıfındadır ve varsayılan deny kalır.
- Yükleme proje scope dışına çıkamaz; çalıştırılabilir dosya yüklenmez veya indirilip çalıştırılmaz.
- Rutin sayfa okuma, kaydırma ve hover observation sınıfındadır ve gereksiz onay istemez.
- `browser.click`, `browser.type`, `browser.select`, `browser.press_key` ve `browser.fill_form` `browser_interaction` sınıfındadır; onay olmadan handler çalışmaz.

Kalan sınır: DNS rebinding tam kapatılmamıştır. Tıklamanın gönderim düğmesi olup olmadığı ayrı bir araçla ayrılmaz; etkileşim yine onay ister. Ayrıntı: [BROWSER_INTELLIGENCE.md](BROWSER_INTELLIGENCE.md).

Durum: kod/test `implemented`; gerçek Firefox + Qwen canlı denendi; `live_verified` kapanışı yapılmadı.

## Model araç keşfi

Modelin gördüğü katalog `ToolGateway.list_tools_for_model` ile üretilir. Bu liste Registry'nin ham etkin araç listesi değildir.

Keşif ve Gateway aynı Policy Engine kararını kullanır. Ayrı bir izin kuralı yoktur. Rust Core politika yapılandırmasını bir kez yükler; Core ve Gateway aynı `PolicyEngine` örneğini paylaşır. Modelin gönderdiği risk, izin veya policy bilgisi yetkilendirme kaynağı değildir.

Listeden gizlenenler:

- kayıtlı olmayan araç
- devre dışı araç
- geçersiz risk sınıfı
- eksik izin
- Policy Engine'in `deny` verdiği araç
- `host_control`, `system_change`, `external_effect`, `destructive`

Onay gerektiren bir araç, onay mekanizması var diye otomatik kullanılabilir sayılmaz. Keşif sırasında onay kimliği verilmez.

Model yalnızca `tool_id`, `name`, `description` ve `input_schema` görür. Risk, izin, onay gerekliliği ve `enabled` model tarafından değiştirilemez.

**Araç listesini görmek yürütme izni değildir.** Gateway, çağrı anında Policy Engine kararını yeniden uygular. Listede olmayan bir araç çağrılırsa yine reddedilir.

Durum: `verified`.

Rust Core, model kataloğunu aynı Gateway keşfinden üretir. Modelin gönderdiği `risk_level` veya `permissions` yok sayılır. Bilinmeyen `tool_id`, bozuk JSON, eksik `call_id` ve yinelenen `call_id` reddedilir. Durum: `implemented`.

## Model bağlantı güvenliği

- Model doğrudan araç çalıştıramaz.
- Model güvenlik politikasını değiştiremez.
- İstemci yalnızca yapılandırılmış uç noktaya bağlanır. Yönlendirme ve ortam proxy'si kapalıdır.
- API anahtarı yapılandırma dosyasına yazılmaz. Ortam değişkeninden okunur.
- API anahtarı `Debug` çıktısına ve hata metnine yazılmaz.
- Varsayılan Core açılışı, sunucu kapalıyken `ModelUnavailable` döner; Core llama.cpp sürecini kendisi başlatmaz.
- Yerel Qwen3.5-9B ModelClient gerçek llama.cpp sunucusuna bağlandı; canlı bağlantı, streaming ve tool-call senaryoları denendi. Faz 6 `live_verified` kapanışı henüz yapılmadı. Mock HTTP başarısı tek başına canlı bağlantı kanıtı değildir.
- Tek ana model `Qwen3.5-9B` `Q4_K_M`'dir. Fallback ve bulut yasaktır.
- İstek gövdesi yapılandırmadan farklı bir model adı taşıyamaz.
- Üretim Core çalışma sırasında başka bir `ModelClient` ile değiştirilemez.
- Test model enjeksiyonu varsayılan üretim API'sinde yoktur. `test-support` özelliği kapalıyken `open_with_model`, `set_model` ve `DisconnectedModelClient` görünmez.
- Loopback kontrolü URL parser ile yapılır. `http://localhost:8080@evil.example/v1` gibi userinfo bypass'ları reddedilir.
- Üretim Core varsayılan olarak depo `config/models.toml` dosyasını okur. `MARATON_MODELS_CONFIG` yalnızca açıkça verilirse alternatif models.toml yükler; loopback ve Qwen3.5-9B kilidi durur. CLI testleri üretim 8080 uç noktasını değiştirmez.
- Ollama 4B veya başka model yedek olarak kullanılmaz.
- Sağlık kontrolü model kimliğinin yerine geçmez. Yanlış model hazır sayılmaz.
- Qwen XML parser yalnızca çağrı adayı üretir. Araç çalıştırmaz.

Durum: `implemented`.

## GUI gözlem dosya güvenliği

Ayrı UID sınırı: `maraton-gui-collector` `maraton-collector` kullanıcısı altında çalışır. Kalıcı depolama `/var/lib/maraton-gui-collector` `0700` ve collector UID'sine aittir. Ana uygulama bu dizini doğrudan okuyamaz veya yazamaz. IPC Unix soketi `/run/maraton-gui-collector/collector.sock` üzerindedir; sunucu istemci UID'sini `SO_PEERCRED` ile doğrular, istemci sunucunun ayrı UID'de çalışmasını ister. `0700` dizin aynı UID saldırısına karşı yeterli değildir. Üretim yolu taşınabilir varsayılanları `config/maraton.toml` `[gui]` bölümünden okur; `MARATON_APP_CONFIG` açık ve boş değilse bu override her zaman önceliklidir ve bulunamayan/bozuk override fail-closed hata verir. Makineye özel UID ve soket değerleri repository dışındaki `${XDG_CONFIG_HOME:-$HOME/.config}/maraton/gui-runtime.toml` dosyasından (`0600`, üst dizin `0700`, override: `MARATON_GUI_RUNTIME_CONFIG`) okunur. Tracked `config/maraton.toml` sabit host UID içermez. Ortam değişkenleri en yüksek öncelikli belgelenmiş override'dır. Broker yapılandırılmış üretim yolunda GUI oturum kontrolü Core ortamındaki `WAYLAND_DISPLAY`/`DISPLAY` değerine değil broker `health()` yanıtına dayanır. Collector veya broker yoksa, UID yapılandırılmamışsa veya broker bağlantısı başarısızsa `collect_gui` fail-closed reddeder; yerel helper yoluna sessiz fallback yoktur. Runtime config güncelleyicisi config dizinindeki `.gui-runtime.lock` dosyasını `O_NOFOLLOW` ile açar, sahibi hedef kullanıcı ve izni `0600` değilse reddeder, kilidi config okumasından atomik rename + dizin fsync bitene kadar tutar. Aynı-UID yerel depolama yalnızca `test-support` altındaki açık `allow_insecure_local_gui_storage_for_tests()` çağrısıyla açılır. Yerel helper yalnızca `allow_local_gui_helper_for_tests()` ile açılır. Broker gözleminde `session_id_hash` Core ortam değişkenlerinden değil, broker `health()` yanıtından alınır; `capture_observation()` ve `revalidate_gui_evidence()` bu doğrulanmış broker oturum özetiyle eşleşmek zorundadır.

Ayrılmış portal broker mimarisi: collector dosya alanı ayrı host UID'sinde tutulur, ana uygulama bu dizini doğrudan değiştiremez. Oturum UID'sinde çalışan küçük `maraton-gui-portal-broker` daemon'ı AT-SPI ve `xdg-desktop-portal` erişimini anonim `memfd` descriptor'larıyla (`0600`) yürütür; disk üzerinde geçici observation dosyası oluşturmaz. Capture `memfd` `MFD_ALLOW_SEALING` ile oluşturulur; helper kapandıktan sonra `F_SEAL_WRITE`, `F_SEAL_GROW`, `F_SEAL_SHRINK` ve `F_SEAL_SEAL` uygulanır ve `F_GET_SEALS` ile doğrulanır. Mühürsüz veya eksik mühürlü `memfd` okunmaz. İstemciler `SO_PEERCRED` UID listesiyle doğrulanır. Yetkisiz UID reddinde sunucu Security çerçevesini yazar, yazma yönünü kapatır ve istemci yanıtı okuyup bağlantıyı kapatana veya kısa drain süresi dolana kadar soketi açık tutar. Bu drain kabul döngüsünden ayrı yürür; tutulan yetkisiz bağlantı sonraki istemciyi bekletmez. User namespace veya bubblewrap host UID izolasyonu sayılmaz.

Süreç yetkileri:
- Ana uygulama / Verification Engine: üretimde gözlemi Portal Broker'dan alır ve diskte observation dizini açmaz; kalıcı screenshot'ı IPC ile ayrı UID daemon'a bırakır. Model, Tool Gateway veya kullanıcı girdisi collector UID'sini veya depolama politikasını değiştirmez.
- Portal broker (`maraton-gui-portal-broker`): oturum UID'sinde `systemd --user` servisi olarak çalışır, yalnızca `Health` ve `CaptureObservation` kabul eder, Python helper'ı ve capture tamponunu anonim `memfd` üzerinden çalıştırır, collector deposuna erişmez. Socket dizini `0700`, socket `0600` olmalıdır. GUI oturumu veya `XDG_RUNTIME_DIR` yoksa fail-closed kapanır.
- Portal helper: oturum D-Bus/AT-SPI kullanır. Capture'ı yalnızca miras alınan descriptor'a yazar. Observation dizinine path ile girmez. Portalın Pictures/Resimler kaynağını silmez. Capture dosyasını path ile oluşturmaz veya silmez. Regular capture `nlink == 1` olmalıdır. Anonim `memfd` için `nlink == 0` yalnızca `/memfd:` hedefinde kabul edilir; silinmiş regular file kabul edilmez. Helper yazımı mühürsüz `memfd` ister; okuyucu tam seal kümesi ister. Portal screenshot kilidi `O_NOFOLLOW`, güvenilir `XDG_RUNTIME_DIR`, UID ve `0600` kontrolüyle alınır; `XDG_RUNTIME_DIR` yoksa `/tmp/maraton-gui-runtime-{uid}` `0700` dizini kullanılır. Screenshot arayüzü yoksa helper traceback yerine JSON fail-closed döner.
- Ayrı UID collector (`maraton-gui-collector`): kendi `0700` dizinine yazar, okur ve siler; `--allow-uid` listesi dışındaki istemcileri reddeder; boş allowlist ile başlamaz ve boş listede bağlantıyı fail-closed reddeder; GNOME/Wayland/D-Bus oturumuna erişmez.

`fstatat()` ardından `unlinkat()` atomik inode silmesi değildir. Temizlik, açık descriptor kimliğini okuyup adın hâlâ aynı inode'a işaret ettiğini kontrol eder; kontrol ile `unlinkat` arasındaki yarış aynı UID saldırganı için kapanmaz. Cleanup hatası `evidence_cleanup_failed` audit kaydına yazılır. Drop içindeki temizlik hatası süreç içi kayıtta tutulur ve sonraki Engine açılışında veya collect sonunda audit'e alınır. Restart sonrası yarım observation dizinleri, kayıp screenshot ve receipt bağı kopuk kayıtlar orphan olarak tespit edilir; otomatik silinmez.

Test durumu: `same_uid_attacker_process_can_mutate_observation_workspace` yerel test yolunda (yalnızca `allow_insecure_local_gui_storage_for_tests()` ile) aynı UID riskini kanıtlar. `collect_gui_fails_closed_without_separate_uid_collector` üretim yolunun collector yokken yerel yola düşmediğini doğrular. `collect_gui_fails_closed_without_portal_broker_when_collector_configured` broker yokken yerel helper fallback olmadığını doğrular. Kurulu ayrı UID collector ile `same_uid_attacker_cannot_mutate_protected_collector_files`, `different_uid_process_cannot_access_observation_workspace` ve `installed_separate_uid_collector_blocks_same_uid_host_access` host UID'nin `/var/lib/maraton-gui-collector` dizinine doğrudan erişemediğini doğrular. `0700` bit kontrolü başarı sayılmaz. `memfd` seal, `nlink`, geçersiz PNG, boyut sınırı, kapalı descriptor, regular olmayan descriptor ve izin testleri birim/bütünleşme düzeyinde geçmiştir. Canlı `live_portal_broker_memfd_collects_via_separate_uid_collector` test sürecinin başlattığı broker ile geçmiştir. Canlı `live_systemd_portal_broker_collects_via_separate_uid_collector` bu makinede kurulu `systemd --user` servisi ile geçmiştir. Bu canlı sonuçlar Faz 8 `accepted` veya `live_verified` kapanışı değildir.

Bu yol Computer Use değildir; mouse ve klavye Faz 12'dedir. Faz 8 `accepted` değildir.

## Bellek güvenliği

Rutin bellek okuma, yazma, arama ve güncelleme onay istemez. Durum: `verified`.

Uygulanan kontroller:

- parametreli SQL
- path traversal reddi
- export/import yol doğrulaması
- JSON boyut sınırı
- geçersiz kategori ve metadata reddi
- SQLite bütünlük kontrolü
- import transaction
- kesin sır kalıplarının kaydedilmemesi
- belirsiz hassas eşleşmenin kesin sır sayılmaması

Politika dosyası gevşetilmemiştir. Host kontrolü kapalıdır.

Konuşma bağlamı bellek kayıtlarından ayrıdır. Bu fazda otomatik hafıza öğrenme veya geçmiş silme yoktur.

## API güvenliği

API ileride yalnızca `127.0.0.1` üzerinde dinleyecektir. Yapılandırma: `implemented`. Sunucu: `not_implemented`.

Localhost tek başına güvenlik sınırı değildir. Kimlik doğrulama kodu: `not_implemented`.

## Denetim, önizleme, geri alma

| Özellik | Durum |
| --- | --- |
| Denetim kaydı modeli | implemented |
| Bellek içi denetim arayüzü | verified |
| Ham argümanların kayda yazılmaması | verified |
| Kalıcı SQLite veya dosya denetim yazımı | implemented (execution audit; Memory/Evidence DB kullanılmaz) |
| İşlem önizlemesi | implemented (project_change/destructive preview; argüman hash bağı; paket ve yapılandırma preview kurulumu açmaz) |
| Proje dosyası geri alma | planned |

Karar denetimi alanları: `timestamp`, `tool_id`, `decision`, `risk_level`, `reason`, `approval_required`, `execution_performed`.

Execution audit alanları: `execution_id`, `task_id`, `tool_id`, `timestamp`, `decision`, `risk_level`, `approval_required`, `approval_result`, `execution_status`, `execution_performed`, `handler_invoked`, `side_effect_state`, `duration`, `error_category`, `idempotency_result`. Ham argüman, API anahtarı ve token yazılmaz. Audit yazımı başarısızsa execution başarılı gösterilmez. Handler başladıktan sonra süreç çökerse anahtar belirsiz kalır ve otomatik retry yapılmaz.

## Yeniden deneme güvenliği

Model istemcisi bağlantı hatası, HTTP 429 ve geçici 5xx için sınırlı yeniden deneme yapar. Geçersiz JSON otomatik tekrarlanmaz. Executor handler öncesinde idempotency anahtarını atomik rezerve eder. `idempotent` ve `conditional` başarılı kayıtta önceki sonucu döndürür; belirsiz veya yarım kayıtta yeniden çalıştırmaz. `non_idempotent` belirsiz sonuçta otomatik tekrar yoktur. İptalden sonra yeni handler başlatılmaz. Yürütme yalnızca Gateway `invoke_call` yolundadır.

Durum: model HTTP yeniden denemesi `implemented`. Executor idempotency `implemented`, `tested`.
