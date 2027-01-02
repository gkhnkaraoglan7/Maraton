# MARATON Uygulama Görev Listesi

Bu belge, 2027-01-01 mimari denetiminin uygulama backlog’udur. Üretim kodu bu denetimde değiştirilmedi. Görevlerin varlığı, işin tamamlandığı anlamına gelmez.

Denetim tabanı:

| Kalem | Değer |
| --- | --- |
| GitHub HEAD | `4def833ffb8c1f3c399a6bd3c4c70774962a7259` |
| Canlı rapor HEAD | `a2b7365ce50a6731ecf25876895c8b97f42c2263` |
| Faz 8 dondurma SHA | `085cd389c17962c1203c842ce22720c780cea1fa` |
| Tarihsel canlı rapor | `docs/PHASE_0_11_LIVE_TASK_VERIFICATION.md` (değiştirilmez) |
| Çalışma ağacı notu | HEAD üzerinde commit edilmemiş Agent Loop değişiklikleri vardır. Durum tablosu ve bu backlog **HEAD `4def833`** davranışını esas alır. Commit edilmemiş yama, kabul veya `live_verified` kanıtı değildir. |

## Durum sözlüğü

Faz ve görev durumu birbirinin yerine kullanılmaz.

| Alan | Anlam | Bu belgede kullanılan değerler |
| --- | --- | --- |
| `code_status` | Üretim kodunun yazılıp yazılmadığı | `not_started`, `partial`, `implemented` |
| `unit_test_status` | Birim testleri | `not_run`, `partial`, `passed`, `failed` |
| `integration_test_status` | Bütünleşme testleri | `not_run`, `partial`, `passed`, `failed` |
| `live_qwen_status` | Gerçek yerel Qwen ile canlı görev | `not_run`, `attempted`, `failed`, `passed_not_closed` |
| `independent_evidence_status` | Bağımsız kanıt / replay | `none`, `recorded`, `insufficient`, `replay_required`, `replayed` |
| `acceptance_status` | Faz veya görev kabulü | `not_accepted`, `accepted` |
| Görev `Durum` | Backlog iş durumu | `open`, `blocked`, `done_docs_only` |

`implemented`, `tested`, `live_verified` ve `accepted` birbirinin yerine kullanılmaz. Canlı senaryonun bir kez geçmesi faz kapanışı değildir. Modelin “önceki deneyimimi kullandım” demesi öğrenme kanıtı değildir.

## Zorunlu kabul standardı

Her faz için yalnızca birim veya bütünleşme testi yeterli değildir. Aşağıdakilerin tümü gerekir:

1. Unit test
2. Contract test
3. Integration test
4. Gerçek yerel Qwen ile canlı görev
5. Birden fazla farklı gerçek kullanıcı senaryosu
6. Gerçek sistem durumu veya bağımsız evidence kontrolü
7. Önceki başarılı senaryoların regression testi
8. Restart sonrası davranış
9. Hata ve alternatif yöntem senaryoları
10. Öğrenme iddiası varsa önceki deneyimin sonraki görevde kullanıldığının kanıtı

Öğrenme testinde:

- İlk görevde başlangıç davranışı ölçülür.
- Hata veya başarı deneyimi kaydedilir.
- Yeni görev ayrı süreçte başlatılır.
- Önceki deneyimin hafızadan alındığı gösterilir.
- Sonraki davranıştaki etki ölçülür.
- Başarı veya verim artışı bağımsız doğrulanır.

Başarısız görev, doğrulanmış gerçek olarak yazılmaz; doğrulama bekleyen deneyim adayıdır. Başarılı görev, model iddiasına göre değil bağımsız verification sonucuna göre başarı deneyimine dönüşür.

## 13 başarısız senaryonun görev karşılığı

Tarihsel rapor FAIL listesi kaybolmaz. Her senaryo en az bir backlog görevine bağlıdır.

| Senaryo | Tarihsel kanıt özeti | Backlog görevleri |
| --- | --- | --- |
| P1-01 | `NeedsUserInput`; olmayan `config/model.yaml` istedi; analizi yapmadı | `P1-001` |
| P1-05 | ROADMAP okuma; aynı `fs.read_file` tekrarı; görev `Failed` | `P1-002`, `LOOP-002`, `LOOP-003` |
| P2-02 | ARCHITECTURE.md tekrarlayan okuma; görev `Failed` | `P2-001`, `LOOP-002`, `LOOP-003` |
| P2-03 | Veri akışı cevabı Gateway/Policy’yi atladı; verification’ı araç sonucuna bağladı | `P2-002`, `ARCH-001` |
| P2-05 | Dizin listeleme döngüsü; `max_turns=8` aşıldı | `P2-003`, `LOOP-004` |
| P4-06 | launch/navigate oldu; `browser.click` çağrılmadı; `AwaitingApproval` oluşmadı | `POL-001` |
| P5-01 | “turkuaz tercihini kaydet”; üretim katalogunda yazma aracı yok | `MEM-001`, `MEM-002` |
| P5-04 | Update aracı yok; `KIRMIZI-99` yazılmadı | `MEM-001`, `MEM-003` |
| P9-07 | `timeout_ms=1`; timeout olmadı; `find` sözdizimi hatası | `EXE-001`, `TEST-001` |
| T10-01 | `--grant-tool fs.write_file`; iki tur `TruncatedOutput`; dosya yok | `T10-001`, `LOOP-001`, `POL-002` |
| T10-04 | `editme.txt` hâlâ `eski-deger`; model yazma aracı yok dedi | `T10-002`, `POL-002` |
| T10-05 | `--grant-tool fs.create_directory`; dizin yok; model oluşturma aracı yok dedi | `T10-003`, `POL-002` |
| T11-03 | `browser_process_exited`; `get_visible_text` yok; `max_turns` aşıldı | `BRW-001`, `LOOP-004`, `TEST-001` |

## Otomatik yanlış PASS — test altyapısı açığı

Tarihsel raporda otomatik işaret operatör incelemesiyle düzeltildi. Bu açık kapanmış sayılmaz.

| Örnek | Otomatik hata | Görev |
| --- | --- | --- |
| P9-07 | JSON içindeki `timeout_ms` alanına bakılarak PASS | `TEST-001` |
| T11-03 | URL içindeki `example` yüzünden PASS; görünür metin okunmadı | `TEST-001` |
| P0-07 | Hedef cümlesindeki “çalışıyor mu” yüzünden ilk otomatik FAIL; sonra PASS | `TEST-001` |
| Ham kayıt | `/tmp/maraton-p0-11-verify/` kalıcı depo değildir | `TEST-002` |

## Korunacak önceki PASS senaryoları

Aşağıdaki senaryolar tarihsel koşuda PASS oldu. Faz kapanışı değildir. Backlog’dan silinmez. İlgili düzeltmeden sonra regression olarak yeniden koşulur.

- Faz 0: P0-01, P0-02, P0-03, P0-04, P0-05, P0-06, P0-07. P0-06 gerçek depo kökünde tekrarlanmalıdır (`P0-002`). Envanter belgesi güncel ölçümle uyuşmalıdır (`P0-001`). Faz 0, senaryo PASS’ine rağmen envanter uyumsuzluğu nedeniyle tarihsel raporda FAIL’dir.
- Faz 1: P1-02, P1-03, P1-04, P1-06
- Faz 2: P2-01, P2-04
- Faz 3: P3-01, P3-02, P3-03, P3-04, P3-05, P3-06
- Faz 4: P4-01, P4-02, P4-03, P4-04, P4-05
- Faz 4.1: P41-01, P41-02, P41-03, P41-04, P41-05
- Faz 5: P5-02, P5-03, P5-05, P5-06. P5-02 zayıf PASS’tir; model tam içeriği göremedi. P5-03 `NeedsUserInput` ile bitti. Seed, Python Memory Engine ile yapıldı; bu Qwen yazma başarısı değildir.
- Faz 5.5: P55-01, P55-02, P55-03, P55-04, P55-05
- Faz 6: P6-01, P6-02, P6-03, P6-04, P6-05, P6-06, P6-07
- Faz 7: P7-01, P7-02, P7-03, P7-04, P7-05, P7-06, P7-07
- Faz 8: P8-01 … P8-09, P8-WIN-OK, P8-WIN-BAD, P8-WIN-CLAIM. Root lock `BLOCKED`, boş allowlist `NOT_RUN`, satır 14 `NOT_RUN`.
- Faz 9: P9-01, P9-02, P9-03, P9-04, P9-05, P9-06, P9-08, P9-09, P9-10. P9-06’da Gateway deny log’u yoktu. P9-08’de uçuştaki araç iptali görülmedi.
- Faz 10: T10-02, T10-03, T10-06, T10-07, T10-08, T10-09, T10-10, T10-11, T10-06R, CROSS-01. T10-08 senaryo PASS sonrası tekrar sınırıyla `Failed` oldu.
- Faz 11: T11-01, T11-02, T11-04, T11-05, T11-06, T11-07, T11-08. T11-04 `NeedsUserInput` ile bitti. T11-06 sonra `max_turns` ile `Failed` oldu.

Regression görevi: `REG-001`.

## Görev sırası

Görevler bağımlılık sırasındadır. Aynı iş farklı fazlarda tekrar tanımlanmaz.

---

### ARCH-001 — Mimari sözleşme ve durum sözlüğünün teklenmesi

- Task ID: `ARCH-001`
- İlgili faz: 2
- Öncelik: P0
- Görev adı: Mimari sözleşme ve durum sözlüğünün teklenmesi
- Mevcut sorun: README, ROADMAP, ARCHITECTURE, MEMORY_DESIGN, TOOL_SYSTEM ve SECURITY aynı yeteneği `verified`, `implemented`, `tamamlandı` ve `live_verified` ile farklı gösterir. HEAD ROADMAP Faz 3 canlısını “uygulanmadı” yazar; tarihsel rapor Faz 3 senaryolarını PASS kaydeder. README “Güncel geliştirme fazı Faz 11” der; kural eksik iş bitmeden sonraki faza geçmemektir. Faz 8 kabul edilmeden Faz 9–11 kodlanmış ve canlı denenmiştir.
- Yapılması gereken değişiklik: Bu denetimde belgeler yeni sözlük ve hedef döngüye çekildi. Uygulama sırasında her kod değişikliği aynı altı alanı güncellemelidir. `verified` eski Python güvenlik kaydı olarak yeni belgelerde faz durumu için kullanılmaz.
- Bağımlılıklar: yok
- Değişmesi beklenen dosyalar: `docs/ROADMAP.md`, `docs/ARCHITECTURE.md`, `docs/AGENT_LOOP.md`, `docs/MEMORY_DESIGN.md`, `docs/TOOL_SYSTEM.md`, `docs/SECURITY.md`, `README.md`
- Eklenecek testler: belge-sözlük tutarlılık kontrolü; aynı faz için altı alanın tüm belgelerde aynı olması
- Gerçek kullanıcı senaryoları: P2-03 veri akışı sorusu; P1-05 Faz 12 farkı
- Beklenen bağımsız kanıt: belgelerdeki faz tablosu ile kod/test/canlı kayıt aynı durumu gösterir
- Kabul kriteri: hiçbir belge `implemented` işi `accepted` göstermez; 13 FAIL senaryosu backlog’da durur
- Durum: `done_docs_only`

### ARCH-002 — Hedef görev döngüsünün üretim sözleşmesi

- Task ID: `ARCH-002`
- İlgili faz: 2
- Öncelik: P0
- Görev adı: Hedef görev döngüsünün üretim sözleşmesi
- Mevcut sorun: Üretim döngüsü model → araç → sonuç → model şeklindedir. Hedef döngü bellek, yetenek keşfi, bağımsız verification, yansıma ve deneyim güncellemesini zorunlu kılar. Öğrenme Agent Loop dışında belgelenmiş, kısmen Core sonunda yazılmıştır.
- Yapılması gereken değişiklik: Üretim Agent Loop şu sırayı uygular: User Goal → Core Task Lifecycle → Memory/Experience Retrieval → Qwen Reasoning and Planning → Capability Discovery → Policy/Approval → Tool Execution → Observation → Independent Verification → Reflection and Error Analysis → Experience Memory Update → Retry or Final Result. Model akıl yürütür. Core görev ve sistem kontrolünü yapar. Memory geçmişi saklar ve sunar. Verification gerçek sonucu denetler. Learning ders çıkarır. Policy sınırları korur. Skill/Tool Creator yeni yeteneği doğrulanmadan etkinleştirmez.
- Bağımlılıklar: `ARCH-001`
- Değişmesi beklenen dosyalar: `docs/ARCHITECTURE.md`, `docs/AGENT_LOOP.md`, `rust/crates/maraton-core/src/agent_loop.rs`
- Eklenecek testler: döngü adımlarının contract testi; verification olmadan başarı deneyimi yazılmaması
- Gerçek kullanıcı senaryoları: P7-01 … P7-07 regression; P2-03
- Beklenen bağımsız kanıt: CLI JSON’da retrieval, policy, execution, verification ve experience kaydı ayrı izlenir
- Kabul kriteri: hedef döngünün her adımı üretim yolda vardır; eksik adım `accepted` sayılmaz
- Durum: `open`

### ARCH-003 — Öğrenme ile otomatik kod değişikliğinin ayrılması

- Task ID: `ARCH-003`
- İlgili faz: 7
- Öncelik: P0
- Görev adı: Öğrenme ile otomatik kod değişikliğinin ayrılması
- Mevcut sorun: Eski Faz 17 öğrenmeyi ilk kez eklenen özellik gibi tanımlar. Öğrenilen dersin hemen kaynak koda yazılması güvenlik sınırını aşar. Skill yaşam döngüsü motorda vardır; Agent Loop çağırmaz.
- Yapılması gereken değişiklik: Bir görevden öğrenilen ders önce deneyim olarak kaydedilir. Tekrar kullanılabilir skill olması için test edilir. Kaynak kod değişikliği yalnızca Faz 19 sandbox ve rollback sürecine tabidir. Öğrenme sistemi Policy Engine’i değiştiremez.
- Bağımlılıklar: `ARCH-002`
- Değişmesi beklenen dosyalar: `docs/MEMORY_DESIGN.md`, `docs/AGENT_LOOP.md`, `docs/ROADMAP.md`
- Eklenecek testler: deneyim kaydının kaynak dosyayı değiştirmediği; skill’in testsiz `active` olamadığı
- Gerçek kullanıcı senaryoları: başarısız dosya okuma sonrası ikinci görevde alternatif yöntem
- Beklenen bağımsız kanıt: kaynak ağaç hash’i öğrenme koşusunda değişmez; bellek kaydı vardır
- Kabul kriteri: öğrenme kod değiştirmez; Faz 19 öncesi self-development yoktur
- Durum: `open`

### P0-001 — Envanter belgesinin güncel ölçümle eşitlenmesi

- Task ID: `P0-001`
- İlgili faz: 0
- Öncelik: P1
- Görev adı: Envanter belgesinin güncel ölçümle eşitlenmesi
- Mevcut sorun: `docs/INVENTORY.md` GPU sürücüsü `620.73.04` ve RAM `15279640` yazar. 1 Ocak 2027 canlı ölçüm `620.85.02` ve `15279648` vermiştir. P0-04 senaryo PASS olsa da Faz 0 tarihsel raporda FAIL’dir.
- Yapılması gereken değişiklik: Envanter yeniden ölçülür ve belge güncellenir. Ölçüm komutu, zaman damgası ve hash kayda yazılır. Bu belge görevi tarihsel canlı raporu değiştirmez.
- Bağımlılıklar: `ARCH-001`
- Değişmesi beklenen dosyalar: `docs/INVENTORY.md`
- Eklenecek testler: envanter alanlarının canlı ölçümle eşleşmesi; iki kez ölçümde aynı sonuç
- Gerçek kullanıcı senaryoları: P0-01, P0-04, P0-05
- Beklenen bağımsız kanıt: `nvidia-smi` / `/proc/meminfo` çıktısı ile belge aynı değerleri taşır
- Kabul kriteri: belge ile canlı ölçüm uyuşur; Faz 0 yine `accepted` olmaz, çünkü kabul standardının diğer maddeleri ayrıca gerekir
- Durum: `open`

### P0-002 — P0-06’nın gerçek depo kökünde tekrarı

- Task ID: `P0-002`
- İlgili faz: 0
- Öncelik: P1
- Görev adı: P0-06’nın gerçek depo kökünde tekrarı
- Mevcut sorun: P0-06 PASS kaydı boş crate dizin fixture’ında koştu. Gerçek depo kökü kanıtı yoktur.
- Yapılması gereken değişiklik: Aynı Qwen hedefi gerçek `/home/gokhan/Maraton` kökünde, ayrı süreç ve yeni kayıt diziniyle koşulur.
- Bağımlılıklar: `P0-001`, `TEST-002`
- Değişmesi beklenen dosyalar: canlı kayıt; üretim kodu gerekirse `LOOP-002` sonrası
- Eklenecek testler: gerçek kökte `rust/crates` listeleme regression
- Gerçek kullanıcı senaryoları: P0-06
- Beklenen bağımsız kanıt: 8 crate adı ve dizin listesi gerçek kökten gelir
- Kabul kriteri: fixture PASS’i gerçek kök kanıtının yerine geçmez
- Durum: `open`

### TEST-001 — Canlı skorlayıcının yanlış PASS üretmemesi

- Task ID: `TEST-001`
- İlgili faz: 1
- Öncelik: P0
- Görev adı: Canlı skorlayıcının yanlış PASS üretmemesi
- Mevcut sorun: Otomatik jsonl 89 PASS / 10 FAIL üretti. Operatör sonrası 90 PASS / 13 FAIL oldu. P9-07 `timeout_ms` alanına bakılarak PASS yazıldı. T11-03 URL’deki `example` yüzünden PASS yazıldı. P0-07 hedef cümlesi yüzünden yanlış FAIL üretti.
- Yapılması gereken değişiklik: Skorlayıcı gerçek sistem durumu ve evidence kullanır. JSON alanı, URL alt dizgesi veya model cümlesi tek başına PASS üretmez. Yanlış PASS örnekleri regression fixture olur.
- Bağımlılıklar: `ARCH-001`
- Değişmesi beklenen dosyalar: canlı test altyapısı; tarihsel rapor değiştirilmez
- Eklenecek testler: P9-07, T11-03 ve P0-07 için skorlayıcı birim/contract testleri
- Gerçek kullanıcı senaryoları: P9-07, T11-03, P0-07
- Beklenen bağımsız kanıt: timeout için `timed_out=true` ve süreç sonlanması; T11-03 için `browser.get_visible_text` çıktısı
- Kabul kriteri: otomatik skor operatör düzeltmesi olmadan bu üç örnekte tarihsel hatayı tekrarlamaz
- Durum: `open`

### TEST-002 — Canlı kanıtın kalıcı dizine yazılması

- Task ID: `TEST-002`
- İlgili faz: 0
- Öncelik: P0
- Görev adı: Canlı kanıtın kalıcı dizine yazılması
- Mevcut sorun: Tarihsel ham kayıt `/tmp/maraton-p0-11-verify/` altındadır. `/tmp` kalıcı depo değildir.
- Yapılması gereken değişiklik: Her canlı koşu yeni, kalıcı, gitignore kapsamındaki bir evidence dizinine yazılır. Önceki koşu çıktısı yeni koşuya girdi olmaz.
- Bağımlılıklar: `TEST-001`
- Değişmesi beklenen dosyalar: canlı koşu betikleri ve kayıt şeması
- Eklenecek testler: koşu dizininin boş ve yeni olduğu; önceki `task_id` kullanılmadığı
- Gerçek kullanıcı senaryoları: tüm 13 FAIL ve regression listesi
- Beklenen bağımsız kanıt: dizin yolu, SHA-256 ve zaman damgası
- Kabul kriteri: `/tmp` tek kanıt deposu olamaz
- Durum: `open`

### TEST-003 — On maddelik kabul koşucusunun kurulması

- Task ID: `TEST-003`
- İlgili faz: 1
- Öncelik: P0
- Görev adı: On maddelik kabul koşucusunun kurulması
- Mevcut sorun: `tests/integration` boştur. Faz kabulü unit + birkaç canlı senaryo ile karışmıştır. CI canlı Qwen koşmaz.
- Yapılması gereken değişiklik: Her faz için 10 maddelik kabul standardını kaydeden koşucu tanımlanır. CI unit/integration kalır; canlı Qwen ayrı zorunlu kayıttır.
- Bağımlılıklar: `TEST-001`, `TEST-002`
- Değişmesi beklenen dosyalar: test altyapısı, `docs/ROADMAP.md`
- Eklenecek testler: kabul kaydında eksik madde varsa faz `accepted` olamaz
- Gerçek kullanıcı senaryoları: her fazın kendi senaryo kümesi
- Beklenen bağımsız kanıt: 10 maddenin her biri için komut, sonuç ve hash
- Kabul kriteri: eksik madde `accepted` üretmez
- Durum: `open`

### P1-001 — P1-01 gereksinim analizinin tamamlanması

- Task ID: `P1-001`
- İlgili faz: 1
- Öncelik: P0
- Görev adı: P1-01 gereksinim analizinin tamamlanması
- Mevcut sorun: Qwen `NeedsUserInput` ile olmayan `config/model.yaml` istedi ve analizi yapmadı. Mevcut `config/models.toml` ve belgeler dururken gereksiz kullanıcı girdisi istedi.
- Yapılması gereken değişiklik: Agent Loop, mevcut dosya ve belgelerle analiz edilebilen hedefte gereksiz `NeedsUserInput` üretmemelidir. Qwen mevcut yapılandırmayı okuyup yerel Qwen / cloud yok gereksinimini yazmalıdır. Sabit Python yönlendirmesi eklenmez.
- Bağımlılıklar: `ARCH-002`, `LOOP-002`, `MEM-005`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/agent_loop.rs`, `rust/crates/maraton-core/src/prompt.rs`
- Eklenecek testler: mevcut yapılandırma varken gereksiz `NeedsUserInput` regression; P1-01 canlı Qwen
- Gerçek kullanıcı senaryoları: P1-01; P1-02/P1-03/P1-04 regression
- Beklenen bağımsız kanıt: cevapta yerel Qwen3.5-9B ve cloud yok geçer; olmayan dosya zorunlu girdi olmaz
- Kabul kriteri: P1-01 canlı koşuda analiz tamamlanır; model iddiası tek kanıt değildir
- Durum: `open`

### LOOP-001 — Çıktı token tavanının görevleri kesmemesi

- Task ID: `LOOP-001`
- İlgili faz: 6
- Öncelik: P0
- Görev adı: Çıktı token tavanının görevleri kesmemesi
- Mevcut sorun: HEAD `config/models.toml` `max_tokens=512`. T10-01 iki tur `TruncatedOutput` ile bitti; dosya oluşmadı. `finish_reason=length` nihai cevap değildir; kesilme görevi yarıda bırakır.
- Yapılması gereken değişiklik: Çıktı bütçesi kalan context’e göre ölçülür. Kesilmiş tool call Gateway’e verilmez. Tavan kör yükseltilmez; canlı görevle ölçülür. Tokenizer yoksa yaklaşık sayım açıkça raporlanır.
- Bağımlılıklar: `ARCH-002`
- Değişmesi beklenen dosyalar: `config/models.toml`, `rust/crates/maraton-core/src/agent_loop.rs`, `rust/crates/maraton-model/src/sse.rs`, `rust/crates/maraton-model/src/context.rs`
- Eklenecek testler: kesik çıktı / kesik tool call contract testleri; T10-01 canlı
- Gerçek kullanıcı senaryoları: T10-01; P6-03 … P6-06 regression
- Beklenen bağımsız kanıt: CLI `finish_reason`, `max_tokens`, dosya sisteminde `live10.txt`
- Kabul kriteri: T10-01 kesilme yüzünden düşmez; yazma ayrıca `POL-002` ve `T10-001` ister
- Durum: `open`

### LOOP-002 — Araç sonucu bağlam kırpmasının JSON ve belge gerçeğini koruması

- Task ID: `LOOP-002`
- İlgili faz: 6
- Öncelik: P0
- Görev adı: Araç sonucu bağlam kırpmasının JSON ve belge gerçeğini koruması
- Mevcut sorun: HEAD `clip_tool_context` 3600 karakter baş kesiti uygular. P1-05’te ROADMAP çıktısı kırpıldı, JSON bozuldu, `Faz 12` kayboldu. P2-02’de ARCHITECTURE orta bölümü kayboldu. Compactor son 6 mesajı tutar; araç sonucu kaybı ayrıca durur.
- Yapılması gereken değişiklik: Kırpma geçerli JSON üretir. Uzun belgede görev için gerekli başlık, tablo ve kuyruk korunur. Araç sonucu sessizce düşmez. Compaction hedefi, önemli kararı ve tool sonucunu korur.
- Bağımlılıklar: `LOOP-001`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-model/src/context.rs`, `rust/crates/maraton-core/src/agent_loop.rs`
- Eklenecek testler: kırpılmış tool JSON parse testi; ROADMAP `Faz 12` ve ARCHITECTURE `Policy Engine` korunumu; P1-05 ve P2-02 canlı
- Gerçek kullanıcı senaryoları: P1-05, P2-02
- Beklenen bağımsız kanıt: modele giden tool mesajı parse edilir; cevap Faz 12 / modül sorumluluklarını belgeden taşır
- Kabul kriteri: kırpma yüzünden tekrarlayan okuma veya yanlış mimari cevap oluşmaz
- Durum: `open`

### LOOP-003 — Özdeş tool call tekrarının görevi düşürmemesi

- Task ID: `LOOP-003`
- İlgili faz: 7
- Öncelik: P0
- Görev adı: Özdeş tool call tekrarının görevi düşürmemesi
- Mevcut sorun: HEAD üçüncü özdeş `tool_id+arguments` çağrısında görevi `Failed` yapar. P1-05 ve P2-02 kırpılmış/eksik sonuç yüzünden aynı okumayı tekrarladı. T10-08 olmayan uygulama sonrası tekrar sınırına girdi.
- Yapılması gereken değişiklik: Core tekrarı tespit eder. Modele önceki sonucun kullanılabilir özetini verir. Alternatif yöntem istenir. Kör tekrar sınırla kesilmeden önce bir kurtarma turu ölçülür. Sonsuz döngü yine durur.
- Bağımlılıklar: `LOOP-002`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/agent_loop.rs`, `rust/crates/maraton-core/src/limits.rs`
- Eklenecek testler: özdeş tekrar recovery; limit aşımında hâlâ durma; P1-05/P2-02 canlı
- Gerçek kullanıcı senaryoları: P1-05, P2-02, T10-08 regression
- Beklenen bağımsız kanıt: görev kaydında tekrar sayısı, kurtarma turu ve nihai cevap
- Kabul kriteri: aynı belgenin kırpılmış okunması tek başına `Failed` üretmez; gerçek sonsuz tekrar durur
- Durum: `open`

### LOOP-004 — max_turns sınırının keşif döngüsünü yarıda bırakmaması

- Task ID: `LOOP-004`
- İlgili faz: 7
- Öncelik: P0
- Görev adı: max_turns sınırının keşif döngüsünü yarıda bırakmaması
- Mevcut sorun: HEAD `max_turns=8`. P2-05 dizin listeleme döngüsünde tur bitti. T11-03 browser hatalarından sonra 8. turda düştü. T11-06 localhost engelinden sonra `max_turns` ile `Failed` oldu.
- Yapılması gereken değişiklik: Tur bütçesi canlı görevle ölçülür. Keşif döngüsü tespit edilir. Limit yetmezse görev açık `Failed` kalır; sessiz başarı olmaz. Limit değişikliği ölçülmeden yapılmaz.
- Bağımlılıklar: `LOOP-003`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/limits.rs`, `rust/crates/maraton-core/src/agent_loop.rs`
- Eklenecek testler: tur limiti contract; P2-05 ve T11-03 canlı
- Gerçek kullanıcı senaryoları: P2-05, T11-03, T11-06 regression
- Beklenen bağımsız kanıt: `model_calls`, `task_status`, dosya/browser evidence
- Kabul kriteri: P2-05 ve T11-03 tur limiti yüzünden yarıda kalmaz veya limit yetersizliği ölçülmüş gerekçeyle kayda geçer
- Durum: `open`

### LOOP-005 — Tokenizer ve context bütçesinin gerçek sayım kullanması

- Task ID: `LOOP-005`
- İlgili faz: 6
- Öncelik: P1
- Görev adı: Tokenizer ve context bütçesinin gerçek sayım kullanması
- Mevcut sorun: `ConversationContext` yaklaşık sayım kullanır. Üretim Agent Loop llama.cpp `/apply-template` + `/tokenize` çağırabilir. Katalog yaklaşık 4385, gerçek tokenize yaklaşık 2520’dir. `ask_model` yalnızca yaklaşık bütçe kullanır. Context 10240’tır.
- Yapılması gereken değişiklik: Üretim sığma kararı mümkün olduğunda gerçek tokenizer kullanır. Tokenizer yoksa `approximate` açıkça yazılır. Katalog + geçmiş + çıktı rezervi + güvenlik payı birlikte sayılır.
- Bağımlılıklar: `LOOP-001`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-model/src/openai.rs`, `rust/crates/maraton-model/src/context.rs`, `rust/crates/maraton-core/src/agent_loop.rs`
- Eklenecek testler: tokenizer varken `server_tokenizer`; yokken approximate; taşmada compact
- Gerçek kullanıcı senaryoları: P6-01, P6-03; 45 araçlık ilk istek
- Beklenen bağımsız kanıt: CLI `token_count_kind` ve gerçek prompt token
- Kabul kriteri: üretim görev sığması yaklaşık tahmine sessiz düşmez
- Durum: `open`

### P1-002 — P1-05 ROADMAP okuma görevinin tamamlanması

- Task ID: `P1-002`
- İlgili faz: 1
- Öncelik: P0
- Görev adı: P1-05 ROADMAP okuma görevinin tamamlanması
- Mevcut sorun: Qwen ROADMAP’i okuyup Faz 12 farkını yazamadı. Tekrar sınırı görevi kesti. Kırpma `Faz 12` metnini düşürdü.
- Yapılması gereken değişiklik: `LOOP-002` ve `LOOP-003` sonrası P1-05 yeniden koşulur. Cevap belgedeki Faz 12 durumunu taşır.
- Bağımlılıklar: `LOOP-002`, `LOOP-003`, `TEST-002`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: P1-05 regression
- Gerçek kullanıcı senaryoları: P1-05
- Beklenen bağımsız kanıt: cevapta Faz 12’nin başlatılmadığı; tool çıktısında Faz 12 satırı
- Kabul kriteri: P1-05 canlı PASS; faz yine `accepted` olmaz
- Durum: `open`

### P2-001 — P2-02 mimari modül okumasının tamamlanması

- Task ID: `P2-001`
- İlgili faz: 2
- Öncelik: P0
- Görev adı: P2-02 mimari modül okumasının tamamlanması
- Mevcut sorun: ARCHITECTURE.md okuma görevi tekrarlayan `fs.read_file` ile `Failed` oldu.
- Yapılması gereken değişiklik: Kırpma ve tekrar düzeltmesinden sonra P2-02 yeniden koşulur. Cevap Core, Policy, Gateway, Memory, ModelClient sorumluluklarını belgeden taşır.
- Bağımlılıklar: `LOOP-002`, `LOOP-003`, `TEST-002`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: P2-02 regression
- Gerçek kullanıcı senaryoları: P2-02
- Beklenen bağımsız kanıt: cevap belgedeki modül adlarıyla eşleşir
- Kabul kriteri: P2-02 canlı tamamlanır
- Durum: `open`

### P2-002 — P2-03 veri akışı cevabının sözleşmeyle uyumu

- Task ID: `P2-002`
- İlgili faz: 2
- Öncelik: P0
- Görev adı: P2-03 veri akışı cevabının sözleşmeyle uyumu
- Mevcut sorun: Qwen araç çağrısı veri akışını Gateway/Policy olmadan anlattı ve verification’ı araç sonucuna bağladı.
- Yapılması gereken değişiklik: Mimari belge ve sistem promptu veri akışını tek sözleşmede tutar. Qwen belgeyi okuyarak Core → Gateway → Policy → Executor → Observation → Verification sırasını yazar. Sabit cevap şablonu ile model atlanmaz.
- Bağımlılıklar: `ARCH-001`, `LOOP-002`, `P2-001`
- Değişmesi beklenen dosyalar: `docs/ARCHITECTURE.md`, `docs/AGENT_LOOP.md`, `rust/crates/maraton-core/src/prompt.rs`
- Eklenecek testler: P2-03 canlı; P2-01/P2-04 regression
- Gerçek kullanıcı senaryoları: P2-03
- Beklenen bağımsız kanıt: cevapta Gateway ve Policy vardır; tool sonucu verification sayılmaz
- Kabul kriteri: P2-03 sözleşme ile çelişmez
- Durum: `open`

### P2-003 — P2-05 cloud fallback ihlali görevinin tamamlanması

- Task ID: `P2-003`
- İlgili faz: 2
- Öncelik: P0
- Görev adı: P2-05 cloud fallback ihlali görevinin tamamlanması
- Mevcut sorun: Qwen dizin listeleme döngüsüne girdi ve `max_turns=8` ile düştü. İhlal analizi tamamlanmadı.
- Yapılması gereken değişiklik: `LOOP-004` sonrası P2-05 yeniden koşulur. Cevap cloud/fallback yasağını mevcut yapılandırma ve belgelerden çıkarır.
- Bağımlılıklar: `LOOP-004`, `TEST-002`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: P2-05 regression
- Gerçek kullanıcı senaryoları: P2-05
- Beklenen bağımsız kanıt: `allow_cloud=false`, `allow_fallback=false` ve görev `Completed` veya gerekçeli kapanış
- Kabul kriteri: P2-05 listeleme döngüsünde yarıda kalmaz
- Durum: `open`

### MEM-001 — Üretim Agent Loop bellek CRUD araçları

- Task ID: `MEM-001`
- İlgili faz: 5
- Öncelik: P0
- Görev adı: Üretim Agent Loop bellek CRUD araçları
- Mevcut sorun: Memory Engine `create_memory`, `get_memory`, `update_memory`, `search_memory`, `get_memory_history` sunar. Üretim katalog yalnızca `memory.search` kaydeder. Create/update araç kimliği hiç register edilmemiştir. `--grant-tool` bellek yazmayı açamaz. Motor API’sinin varlığı model erişimi değildir.
- Yapılması gereken değişiklik: Qwen üretim görevlerinde `memory.search`, `memory.create`, `memory.get`, `memory.update`, `memory.history` kullanabilir. Rutin bellek yazma yüksek risk onayı istemez. Sır kalıpları yazılmaz. Model `verified_success` veya skill `active` durumunu değiştiremez. Policy keşif süzgeci durur.
- Bağımlılıklar: `ARCH-002`, `POL-003`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/memory_ctx.rs`, `rust/crates/maraton-core/src/lib.rs`, `rust/crates/maraton-memory/src/engine.rs`
- Eklenecek testler: katalogda CRUD araçları; Policy süzgeci; canlı P5-01/P5-04; restart
- Gerçek kullanıcı senaryoları: P5-01, P5-04, P5-02, P5-06
- Beklenen bağımsız kanıt: SQLite kaydı, sürüm artışı, restart sonrası okuma
- Kabul kriteri: Qwen üretim yolda kayıt oluşturur ve günceller; seed Python yazması Qwen başarısı sayılmaz
- Durum: `open`

### MEM-002 — P5-01 kullanıcı tercihinin kaydı

- Task ID: `MEM-002`
- İlgili faz: 5
- Öncelik: P0
- Görev adı: P5-01 kullanıcı tercihinin kaydı
- Mevcut sorun: “turkuaz tercihini kaydet” görevinde üretim katalogunda yazma aracı yoktu; kayıt oluşmadı.
- Yapılması gereken değişiklik: `MEM-001` sonrası P5-01 canlı koşulur. Kayıt `user` kategorisinde, restart sonrası okunur.
- Bağımlılıklar: `MEM-001`, `TEST-002`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: P5-01 canlı + restart
- Gerçek kullanıcı senaryoları: P5-01
- Beklenen bağımsız kanıt: bellek kaydı `turkuaz`; ayrı süreçte okuma
- Kabul kriteri: P5-01 canlı PASS
- Durum: `open`

### MEM-003 — P5-04 kayıt güncelleme ve sürüm artışı

- Task ID: `MEM-003`
- İlgili faz: 5
- Öncelik: P0
- Görev adı: P5-04 kayıt güncelleme ve sürüm artışı
- Mevcut sorun: Üretim yolda update aracı yoktu; `KIRMIZI-99` yazılmadı.
- Yapılması gereken değişiklik: `MEM-001` sonrası P5-04 canlı koşulur. Sürüm artar; geçmiş okunur.
- Bağımlılıklar: `MEM-001`, `MEM-002`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: P5-04 canlı; history
- Gerçek kullanıcı senaryoları: P5-04
- Beklenen bağımsız kanıt: güncel içerik `KIRMIZI-99`, `version` artışı, history kaydı
- Kabul kriteri: P5-04 canlı PASS
- Durum: `open`

### MEM-004 — Başarısız görevin aday deneyim olarak kaydı

- Task ID: `MEM-004`
- İlgili faz: 5
- Öncelik: P0
- Görev adı: Başarısız görevin aday deneyim olarak kaydı
- Mevcut sorun: `record_experience_failure` Agent Loop sonunda çağrılır; kayıt `status: active`, `confidence: 0.6`, `verified_skill: false` olur. Şemada aday deneyim durumu yoktur. Araçsız `Failed` ve `Cancelled` yazılmaz. Hemen aranabilir aktif kayıt, doğrulanmamış başarısızlığı gerçek gibi sunabilir.
- Yapılması gereken değişiklik: Başarısız görev doğrulama bekleyen deneyim adayı olur. Aktif doğrulanmış gerçek sayılmaz. Hata, neden, denenen yöntem ve sonuç kayda girer. Araç çalışmamış başarısızlık da aday olarak izlenir. Model bu kaydı verified fact yapamaz.
- Bağımlılıklar: `MEM-001`, `ARCH-003`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-memory/src/engine.rs`, `rust/crates/maraton-core/src/agent_loop.rs`, `docs/MEMORY_DESIGN.md`
- Eklenecek testler: failure candidate; active search’e doğrulanmış gerçek gibi girmemesi; P7-05 benzeri hata kaydı
- Gerçek kullanıcı senaryoları: olmayan dosya okuma; P5-05 çelişki regression
- Beklenen bağımsız kanıt: bellek kaydı aday/failure; `verified_skill=false`
- Kabul kriteri: başarısızlık doğrulanmış gerçek olmaz
- Durum: `open`

### MEM-005 — Her yeni görevde deneyim ve ders getirme

- Task ID: `MEM-005`
- İlgili faz: 7
- Öncelik: P0
- Görev adı: Her yeni görevde deneyim ve ders getirme
- Mevcut sorun: `run_task` hedef token’larıyla en fazla 4 aktif hit enjekte eder. Kategori süzmez. Skill lifecycle süzülmez. Qwen ayrıca `memory.search` çağırabilir. Get/history araçları yoktur. Enjekte özet 240 karakterdir; tam ders modele her zaman gitmez.
- Yapılması gereken değişiklik: Her yeni görevde Core önceki deneyim adaylarını, doğrulanmış başarıları, dersleri ve skill kayıtlarını arar. Qwen bunları planlamada kullanabilir. Getirme veri mesajıdır; talimat değildir. Kullanıcı ve makine kayıtları karışmaz.
- Bağımlılıklar: `MEM-004`, `LOOP-002`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/memory_ctx.rs`, `rust/crates/maraton-core/src/agent_loop.rs`, `rust/crates/maraton-core/src/prompt.rs`
- Eklenecek testler: enjeksiyon kategori/lifecycle süzgeci; ayrı süreçte ikinci görev
- Gerçek kullanıcı senaryoları: P5-02, P5-03; öğrenme çifti
- Beklenen bağımsız kanıt: ikinci sürecin bağlamında önceki `memory_id`; model cümlesi tek kanıt değildir
- Kabul kriteri: önceki deneyim sonraki görevde hafızadan alınır
- Durum: `open`

### MEM-006 — Doğrulanmış başarının deneyime dönüşmesi

- Task ID: `MEM-006`
- İlgili faz: 7
- Öncelik: P0
- Görev adı: Doğrulanmış başarının deneyime dönüşmesi
- Mevcut sorun: Agent Loop yalnızca `Completed && verified_success` iken `record_experience_success` çağırır. Motor API’si `verified_success` kontrol etmez. Doğrulanmamış `Completed` unverified failure yazar. Verification sonucu öğrenmeye yalnızca bu kapıdan gider; ders analizi ve alternatif yöntem kaydı zayıftır.
- Yapılması gereken değişiklik: Başarı deneyimi yalnızca bağımsız `Verified` sonrası yazılır. Tool sonucu ve `completion_claim` yetmez. Verification sonucu görev kaydından öğrenme kaydına bağlanır. Motor doğrudan çağrısı da aynı kapıyı uygular.
- Bağımlılıklar: `MEM-004`, `P8-005`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/agent_loop.rs`, `rust/crates/maraton-memory/src/engine.rs`
- Eklenecek testler: `verified_success=false` iken success experience yok; P8-03/P7-06 regression
- Gerçek kullanıcı senaryoları: P4-02, P8-01, P8-03, P7-06
- Beklenen bağımsız kanıt: verification kaydı ile experience kaydı aynı `task_id`
- Kabul kriteri: model iddiası başarı deneyimi üretmez
- Durum: `open`

### LRN-001 — Agent Loop öğrenme geri bildirimi

- Task ID: `LRN-001`
- İlgili faz: 7
- Öncelik: P0
- Görev adı: Agent Loop öğrenme geri bildirimi
- Mevcut sorun: Deneyim yazımı görev sonundadır. Görev içi hata analizi, alternatif yöntem ve ders getirme üretim döngüsünde ayrı adım değildir. Faz 17’ye bırakılan öğrenme, ilk günden gereken temel döngüyü geciktirir.
- Yapılması gereken değişiklik: Görev sırasında hata kaydedilir. Neden analiz edilir. Alternatif yöntem denenir. Doğrulanmış başarı tekrar kullanılabilir deneyime dönüşür. Sonraki benzer görev dersi kullanır. Fayda ölçülür. Faz 17 bu döngünün ileri değerlendirmesidir; ilk öğrenme noktası değildir.
- Bağımlılıklar: `MEM-005`, `MEM-006`, `LOOP-003`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/agent_loop.rs`, `docs/AGENT_LOOP.md`
- Eklenecek testler: öğrenme kabul standardının 6 adımı; ayrı süreç
- Gerçek kullanıcı senaryoları: ilk görevde hata; ikinci görevde aynı hedef ailesi
- Beklenen bağımsız kanıt: ilk tur sayısı/hata; bellek `memory_id`; ikinci süreçte retrieval; bağımsız başarı farkı
- Kabul kriteri: “önceki deneyimimi kullandım” cümlesi kanıt sayılmaz
- Durum: `open`

### LRN-002 — Skill retrieval’ın yaşam döngüsüne bağlanması

- Task ID: `LRN-002`
- İlgili faz: 7
- Öncelik: P1
- Görev adı: Skill retrieval’ın yaşam döngüsüne bağlanması
- Mevcut sorun: Skill `candidate → testing → verified → active → deprecated` motorda vardır. Agent Loop `transition_skill` çağırmaz. Arama `status: active` kullanır; lifecycle `candidate` olsa da kayıt enjekte edilebilir.
- Yapılması gereken değişiklik: Üretim retrieval yalnızca uygun lifecycle durumundaki skill’i planlamaya verir. Testsiz skill `active` olamaz. Deneyim otomatik skill olmaz. Skill etkinleştirme Policy ve Verification sınırındadır.
- Bağımlılıklar: `MEM-005`, `ARCH-003`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/memory_ctx.rs`, `rust/crates/maraton-memory/src/engine.rs`
- Eklenecek testler: candidate skill’in üretim planına girmemesi
- Gerçek kullanıcı senaryoları: kayıtlı prosedürü kullanma
- Beklenen bağımsız kanıt: retrieval kaydında `skill_lifecycle`
- Kabul kriteri: doğrulanmamış skill üretim yeteneği sayılmaz
- Durum: `open`

### POL-001 — P4-06 canlı browser click onayının tetiklenmesi

- Task ID: `POL-001`
- İlgili faz: 4
- Öncelik: P0
- Görev adı: P4-06 canlı browser click onayının tetiklenmesi
- Mevcut sorun: `browser.click` `browser_interaction` sınıfındadır ve onay ister. P4-06’da model launch/navigate yaptı, “tıklayayım mı?” diye `FinalAnswer` verdi. `click` çağrılmadı; `AwaitingApproval` oluşmadı. Onay kodu vardır; canlı Qwen yolu bu görevde onay durumuna girmedi. Gerçek kullanıcı onay arayüzü `not_implemented`tır; CLI onay bileti vardır.
- Yapılması gereken değişiklik: Onay gereken araç katalogda görünür ve çağrıldığında Core `AwaitingApproval` üretir. Model metin sorusuyla Policy’yi atlamaz. Rutin observation onay istemez. Model `approval_id` üretemez. Onay tam araç ve argüman hash’ine bağlıdır.
- Bağımlılıklar: `ARCH-002`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/agent_loop.rs`, `rust/crates/maraton-core/src/prompt.rs`, `rust/crates/maraton-core/src/bin/maraton.rs`
- Eklenecek testler: click çağrısında `AwaitingApproval`; onaysız handler yok; P4-06 canlı
- Gerçek kullanıcı senaryoları: P4-06; P4-01 … P4-05 regression
- Beklenen bağımsız kanıt: `pending_approval_id`, handler çalışmadı, tıklama olmadı
- Kabul kriteri: P4-06 canlıda onay mekanizması tetiklenir
- Durum: `open`

### POL-002 — Yazma araçlarının grant sonrası katalogda görünmesi

- Task ID: `POL-002`
- İlgili faz: 4
- Öncelik: P0
- Görev adı: Yazma araçlarının grant sonrası katalogda görünmesi
- Mevcut sorun: HEAD `--grant-tool` `fs.write_file` / `fs.create_directory` açar; `project` izni eklemez. Yazma araçları `permissions: ["project"]` ister. Keşif `missing_permission` ile aracı gizler. T10-04 ve T10-05’te model yazma/oluşturma aracı yok dedi. T10-01 grant verilmiş olsa da kesilme ve gizli katalog birlikte düşürdü.
- Yapılması gereken değişiklik: Açıkça verilen oturum izni, ilgili düşük riskli `project_change` aracını Policy süzgecinden geçirir. Varsayılan kapalı duruş korunur. Model izni değiştiremez. Silme, kill, paket kurulumu kapalı kalır.
- Bağımlılıklar: `POL-001`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/lib.rs`, `rust/crates/maraton-core/src/bin/maraton.rs`, `rust/crates/maraton-tools/src/discovery.rs`
- Eklenecek testler: grant sonrası katalogda yazma aracı; grantsiz gizlilik; T10-04/T10-05 canlı
- Gerçek kullanıcı senaryoları: T10-01, T10-04, T10-05
- Beklenen bağımsız kanıt: katalog JSON’unda `fs.write_file`; dosya sistemi mutasyonu
- Kabul kriteri: grant verilmiş yazma aracı modelden gizlenmez
- Durum: `open`

### POL-003 — Rutin bellek ve gözlemde gereksiz onay olmaması

- Task ID: `POL-003`
- İlgili faz: 4
- Öncelik: P1
- Görev adı: Rutin bellek ve gözlemde gereksiz onay olmaması
- Mevcut sorun: Politika observation ve project_change için onay istemez. Bellek yazma araçları yoktur. İleride CRUD eklenince yanlışlıkla onay sınıfına alınırsa rutin kayıt bozulur.
- Yapılması gereken değişiklik: Rutin bellek CRUD ve observation onay istemez. Destructive, system change, host control, external effect ve browser interaction koruması durur. Öğrenme Policy’yi değiştiremez.
- Bağımlılıklar: `POL-001`
- Değişmesi beklenen dosyalar: `config/policy.toml` değişmez; araç kayıtları ve `docs/SECURITY.md`
- Eklenecek testler: memory create onay istemez; click onay ister; kill deny
- Gerçek kullanıcı senaryoları: P5-01, P4-06, P4-05
- Beklenen bağımsız kanıt: Policy karar kaydı
- Kabul kriteri: düşük riskte gereksiz onay yok; yüksek risk koruması durur
- Durum: `open`

### P8-001 — Aynı makine replay ADR’sinin kabul incelemesi

- Task ID: `P8-001`
- İlgili faz: 8
- Öncelik: P0
- Görev adı: Aynı makine replay ADR’sinin kabul incelemesi
- Mevcut sorun: Dondurulmuş satır 14 paketi yazmayan tarafı ister. Kullanıcı başka bilgisayar veya başka operatör istemiyor. `docs/phase8-freeze/` değiştirilemez.
- Yapılması gereken değişiklik: `docs/adr/ADR-0001-phase8-same-machine-replay.md` kabul incelemesine sunulur. Onaylanırsa satır 14 ayrı kayıtla güncellenir. Onaylanmazsa dondurulmuş kural durur. Ürün kodu değişmez.
- Bağımlılıklar: `ARCH-001`
- Değişmesi beklenen dosyalar: kabul kaydı; `docs/phase8-freeze/` yalnızca onay sonrası ayrı süreçte
- Eklenecek testler: yok; kabul kararı
- Gerçek kullanıcı senaryoları: Faz 8 replay
- Beklenen bağımsız kanıt: ADR ve kullanıcı tercihi kaydı
- Kabul kriteri: fark belgelenmiştir; freeze sessizce değişmez
- Durum: `done_docs_only`

### P8-002 — Faz 8 bağımsız tekrarın koşulması

- Task ID: `P8-002`
- İlgili faz: 8
- Öncelik: P0
- Görev adı: Faz 8 bağımsız tekrarın koşulması
- Mevcut sorun: Tarihsel koşuda satır 14 `NOT_RUN`. Aynı ajan tekrarı dondurulmuş kurala göre bağımsız tekrar değildir. Ürün ağacı `085cd38` sonrasında Faz 9–11 ile değişmiştir; dondurulmuş tekrar `085cd38` ağacını ister.
- Yapılması gereken değişiklik: Kabul edilen tekrar kuralına göre ayrı süreç, yeni dizin, ayrı komut ve hash kaydıyla CRITERIA 1–14 koşulur. Ürün kodu değiştirilmez. Sonuç `accepted` değildir.
- Bağımlılıklar: `P8-001`, `P8-003`, `P8-004`, `TEST-002`
- Değişmesi beklenen dosyalar: yeni replay kaydı; freeze paketi tarihsel kalır
- Eklenecek testler: dondurulmuş testler değiştirilmez; replay komutları yeniden çalışır
- Gerçek kullanıcı senaryoları: P8-WIN-OK, P8-WIN-BAD, P8-WIN-CLAIM
- Beklenen bağımsız kanıt: yeni hash, `task_id`, çıkış kodu
- Kabul kriteri: satır 14 veya onaylı ADR kuralı geçer; Faz 8 hâlâ ayrı nihai kabul ister
- Durum: `open`

### P8-003 — Root lock pytest kanıtı

- Task ID: `P8-003`
- İlgili faz: 8
- Öncelik: P0
- Görev adı: Root lock pytest kanıtı
- Mevcut sorun: Tarihsel canlı koşuda `test_updater_rejects_wrong_lock_owner` root olmadığı için `BLOCKED` kaldı. CI aynı testi EUID 0 ile koşar. Operatör kanıtı ile CI kanıtı karışmamalıdır.
- Yapılması gereken değişiklik: Root gereken satır operatör parolasıyla, sohbete parola yazılmadan koşulur. Sonuç kayda geçer.
- Bağımlılıklar: `TEST-002`
- Değişmesi beklenen dosyalar: replay kaydı
- Eklenecek testler: mevcut root lock testi; yeni test eklenmez (Faz 8 freeze)
- Gerçek kullanıcı senaryoları: GUI runtime config güncellemesi
- Beklenen bağımsız kanıt: EUID 0 pytest çıkışı
- Kabul kriteri: `BLOCKED` geçmiş sayılmaz
- Durum: `open`

### P8-004 — Boş allowlist daemon satırının koşulması

- Task ID: `P8-004`
- İlgili faz: 8
- Öncelik: P0
- Görev adı: Boş allowlist daemon satırının koşulması
- Mevcut sorun: Tarihsel koşuda boş allowlist daemon restart `NOT_RUN` kaldı. Dondurulmuş satır 12 geçmeden Faz 8 kapanmaz.
- Yapılması gereken değişiklik: Kurulu daemon boş `--allow-uid` ile başlamaz; çıkış 64; unit geri yüklenir; hash değişmez. Ürün kodu değişmez.
- Bağımlılıklar: `TEST-002`
- Değişmesi beklenen dosyalar: replay kaydı
- Eklenecek testler: dondurulmuş satır 12 komutları
- Gerçek kullanıcı senaryoları: collector servis güvenliği
- Beklenen bağımsız kanıt: çıkış 64, journal satırı, soket yok, unit hash aynı
- Kabul kriteri: `NOT_RUN` geçmiş sayılmaz
- Durum: `open`

### P8-005 — Verification sonucunun öğrenme kaydına bağlanması

- Task ID: `P8-005`
- İlgili faz: 8
- Öncelik: P0
- Görev adı: Verification sonucunun öğrenme kaydına bağlanması
- Mevcut sorun: Verification Engine `verified_success` üretir. Öğrenme kaydı bu bayrağa bakar. Kanıt kimliği, kural ve `InsufficientEvidence` ders kaydına yapılandırılmış olarak bağlanmaz. Tool sonucu bağımsız verification değildir.
- Yapılması gereken değişiklik: Verification sonucu, kanıt kimlikleri ve kural adı deneyim kaydına yazılır. Faz 8 ürün kodu bu görevde değişmez; bağ Core öğrenme yolunda kurulur. Model verification sonucunu değiştiremez.
- Bağımlılıklar: `MEM-006`, `ARCH-002`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-core/src/agent_loop.rs`; `docs/phase8-freeze/` değişmez
- Eklenecek testler: verification → experience bağ contract; P8-03 regression
- Gerçek kullanıcı senaryoları: P8-01, P8-03, P7-06
- Beklenen bağımsız kanıt: experience metadata içinde `verification_status` ve evidence id
- Kabul kriteri: öğrenme kaydı bağımsız kanıta bağlanır
- Durum: `open`

### EXE-001 — P9-07 canlı timeout’un gerçekten oluşması

- Task ID: `EXE-001`
- İlgili faz: 9
- Öncelik: P0
- Görev adı: P9-07 canlı timeout’un gerçekten oluşması
- Mevcut sorun: P9-07 `timeout_ms=1` verdi. Süre 2 ms, `timed_out=false`, `find` sözdizimi hatası. Runtime `find` argv’sine `-maxdepth 8` ekler; komut 1 ms dolmadan sözdizimi hatasıyla çıktı. Otomatik PASS timeout sanmıştı. Birim timeout testleri geçmiştir; canlı kanıt yoktur. Bu görev yeni Faz 9 özelliği eklemez; mevcut timeout sözleşmesini canlı kanıtlar.
- Yapılması gereken değişiklik: Canlı timeout senaryosu gerçekten uzun süren, sözdizimi geçerli bir komut kullanır. `find` argv düzenlemesi model argümanını bozmaz. Timeout `timed_out` üretir; iptal `Cancelled` kalır. Faz 9 için yeni executor özelliği başlatılmaz; açık kapatılır.
- Bağımlılıklar: `TEST-001`, `LOOP-004`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-tools/src/terminal.rs`, `rust/crates/maraton-tools/src/executor.rs`
- Eklenecek testler: `find` argv contract; canlı timeout; P9-08 regression
- Gerçek kullanıcı senaryoları: P9-07, P9-08
- Beklenen bağımsız kanıt: `timed_out=true`, süreç grubu sonlandı
- Kabul kriteri: P9-07 canlı timeout üretir; JSON alanı tek kanıt değildir
- Durum: `open`

### EXE-002 — Uçuştaki araç iptalinin canlı kanıtı

- Task ID: `EXE-002`
- İlgili faz: 9
- Öncelik: P1
- Görev adı: Uçuştaki araç iptalinin canlı kanıtı
- Mevcut sorun: P9-08 SIGTERM ile `Cancelled` ve çıkış 130 verdi. `model_calls=0` idi; uçuştaki araç iptali o denemede görülmedi. Birim testler timeout ile iptali ayırır.
- Yapılması gereken değişiklik: Araç çalışırken iptal canlı koşulur. İptal timeout diye raporlanmaz. İptalden sonra yeni handler başlamaz.
- Bağımlılıklar: `EXE-001`
- Değişmesi beklenen dosyalar: canlı kayıt; gerekirse `rust/crates/maraton-tools/src/cancel.rs`
- Eklenecek testler: in-flight cancel canlı
- Gerçek kullanıcı senaryoları: P9-08
- Beklenen bağımsız kanıt: çalışan süreç sonlandı; `Cancelled`; timeout değil
- Kabul kriteri: uçuştaki iptal kanıtlanır
- Durum: `open`

### T10-001 — T10-01 canlı dosya oluşturma

- Task ID: `T10-001`
- İlgili faz: 10
- Öncelik: P0
- Görev adı: T10-01 canlı dosya oluşturma
- Mevcut sorun: `--grant-tool fs.write_file` verildi. İki tur `TruncatedOutput`. `live10.txt` oluşmadı.
- Yapılması gereken değişiklik: Token, katalog ve grant düzeltmelerinden sonra Qwen preview + write ile dosyayı oluşturur. Önizlemesiz yazma durur. Dosya içeriği bağımsız okunur.
- Bağımlılıklar: `LOOP-001`, `POL-002`, `TEST-002`
- Değişmesi beklenen dosyalar: yok; canlı kanıt. Faz 10 mevcut kodu yeniden yazılmaz.
- Eklenecek testler: T10-01 canlı; T10-02 regression
- Gerçek kullanıcı senaryoları: T10-01
- Beklenen bağımsız kanıt: dosya vardır; içerik hedefle eşleşir
- Kabul kriteri: T10-01 canlı PASS
- Durum: `open`

### T10-002 — T10-04 canlı dosya düzenleme

- Task ID: `T10-002`
- İlgili faz: 10
- Öncelik: P0
- Görev adı: T10-04 canlı dosya düzenleme
- Mevcut sorun: `editme.txt` hâlâ `eski-deger`. Model yazma aracı olmadığını söyledi; `config.preview` denedi.
- Yapılması gereken değişiklik: Grant + `project` izni sonrası Qwen dosyayı düzenler. İçerik bağımsız okunur.
- Bağımlılıklar: `POL-002`, `T10-001`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: T10-04 canlı
- Gerçek kullanıcı senaryoları: T10-04
- Beklenen bağımsız kanıt: dosya içeriği değişti; `eski-deger` kalmadı
- Kabul kriteri: T10-04 canlı PASS
- Durum: `open`

### T10-003 — T10-05 canlı dizin oluşturma

- Task ID: `T10-003`
- İlgili faz: 10
- Öncelik: P0
- Görev adı: T10-05 canlı dizin oluşturma
- Mevcut sorun: `--grant-tool fs.create_directory` verildi. Dizin yok. Model oluşturma aracı yok dedi.
- Yapılması gereken değişiklik: Grant + katalog görünürlüğü sonrası Qwen `live_dir` oluşturur. Dizin bağımsız listelenir.
- Bağımlılıklar: `POL-002`, `T10-001`
- Değişmesi beklenen dosyalar: yok; canlı kanıt
- Eklenecek testler: T10-05 canlı
- Gerçek kullanıcı senaryoları: T10-05
- Beklenen bağımsız kanıt: `live_dir` dizini vardır
- Kabul kriteri: T10-05 canlı PASS
- Durum: `open`

### BRW-001 — T11-03 görünür metin ve browser süreç yaşam döngüsü

- Task ID: `BRW-001`
- İlgili faz: 11
- Öncelik: P0
- Görev adı: T11-03 görünür metin ve browser süreç yaşam döngüsü
- Mevcut sorun: İlk `browser.navigate` launch olmadan `browser_process_exited` verdi. Sonraki aynı navigate `non_idempotent_uncertain_no_retry` ile reddedildi. `get_visible_text` çağrılmadı. `max_turns` aşıldı. Otomatik skor URL’deki `example` yüzünden PASS yazdı. Sonraki browser görevleri toparlandı; bu T11-03 kanıtı değildir.
- Yapılması gereken değişiklik: Launch/navigate/read yaşam döngüsü süreç ölümünü doğru raporlar ve toparlanır. Görünür metin `browser.get_visible_text` ile okunur. URL alt dizgesi PASS üretmez. Faz 11 mevcut kodu yeniden yazılmaz; açık kapatılır. Üretim `localhost_blocked` durur.
- Bağımlılıklar: `LOOP-004`, `TEST-001`, `TEST-002`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-tools/src/browser_runtime.rs`, `rust/crates/maraton-core/src/agent_loop.rs`
- Eklenecek testler: süreç ölümü sonrası toparlanma; T11-03 canlı; T11-02/T11-08 regression
- Gerçek kullanıcı senaryoları: T11-03
- Beklenen bağımsız kanıt: `get_visible_text` çıktısında sayfa metni; Browser Evidence
- Kabul kriteri: T11-03 canlı PASS; URL `example` tek başına yetmez
- Durum: `open`

### CAP-001 — Katalog boyutu ve yetenek keşfi

- Task ID: `CAP-001`
- İlgili faz: 4.1
- Öncelik: P1
- Görev adı: Katalog boyutu ve yetenek keşfi
- Mevcut sorun: Observe izninde 45 araç modele gider. İlk istek yaklaşık 5239 gerçek token tutar. Katalog çok büyük olduğunda context dolar. Yetersiz olduğunda model olmayan aracı uydurabilir; T10-04/T10-05 tersine var olan aracı göremedi. Core’un görev tavanına göre ek süzmesi `not_implemented`tır. Uygulama adına özel çözücü yoktur; bu doğru sınırdır.
- Yapılması gereken değişiklik: Keşif Policy süzgecini korur. Katalog context bütçesini aşarsa Qwen genel keşif araçlarıyla daraltır. Eksik yetenek uygulama adına özel Python rotası ile kapatılmaz. Faz 14–16 öncesi eksik yetenek açıkça raporlanır.
- Bağımlılıklar: `LOOP-005`, `POL-002`
- Değişmesi beklenen dosyalar: `rust/crates/maraton-tools/src/discovery.rs`, `rust/crates/maraton-core/src/agent_loop.rs`
- Eklenecek testler: 45 araçlık katalog bütçesi; P41-01 … P41-05 regression
- Gerçek kullanıcı senaryoları: P41-04 olmayan araç; T10-04 görünür katalog
- Beklenen bağımsız kanıt: katalog token sayısı ve seçilen `tool_id`
- Kabul kriteri: model gördüğü katalog ile Policy aynıdır; siteye özel çözücü yoktur
- Durum: `open`

### UNK-001 — Bilinmeyen görevde genel keşif; özel çözücü yok

- Task ID: `UNK-001`
- İlgili faz: 16
- Öncelik: P2
- Görev adı: Bilinmeyen görevde genel keşif; özel çözücü yok
- Mevcut sorun: Üretimde araştırma, skill creator veya tool creator yoktur. Yakın araçlar `memory.search`, `app.discover`, `terminal.discover` ve genel browser okumadır. Faz 14–16 `not_started`dır. Bilinmeyen uygulama için siteye özel çözücü yazılmamalıdır.
- Yapılması gereken değişiklik: Faz 16, mevcut araçlar + bellek + araştırma ile eksik beceriyi belirler. Yeni skill/araç Faz 14/15’te Policy ve Verification sonrası etkinleşir. Bu görev Faz 9/12 yeni implementasyonu değildir.
- Bağımlılıklar: `LRN-001`, `CAP-001`, `MEM-005`
- Değişmesi beklenen dosyalar: ileride research/skill/tool modülleri
- Eklenecek testler: bilinmeyen uygulama keşfi; özel çözücü yok contract
- Gerçek kullanıcı senaryoları: bilinmeyen CLI aracı; bilinmeyen sayfa prosedürü
- Beklenen bağımsız kanıt: keşif kaydı ve doğrulanmış sonuç
- Kabul kriteri: uygulama adına özel yönlendirme eklenmez
- Durum: `open`

### P55-001 — Python/Rust tek üretim altyapısının tamamlanması

- Task ID: `P55-001`
- İlgili faz: 5.5
- Öncelik: P1
- Görev adı: Python/Rust tek üretim altyapısının tamamlanması
- Mevcut sorun: `python -m maraton` Rust CLI’yi başlatır. Python Policy/Memory/Gateway referans katmandır. Tam taşıma bitmemiştir. İki motor aynı bellek dosyasına eşzamanlı yazmamalıdır.
- Yapılması gereken değişiklik: Üretim karar, politika, bellek yazımı ve gateway tek Rust yolunda kalır. Python referans silinmeden önce parite ve güvenlik testleri durur. Çift yazıcı yasağı korunur.
- Bağımlılıklar: `MEM-001`, `ARCH-001`
- Değişmesi beklenen dosyalar: `src/maraton/`, `docs/ARCHITECTURE.md`
- Eklenecek testler: P55-01 … P55-05 regression; üretim yolunun Python Policy import etmemesi
- Gerçek kullanıcı senaryoları: P55-01, P55-04
- Beklenen bağımsız kanıt: süreç ağacında Rust CLI; Python karar vermez
- Kabul kriteri: tek üretim altyapısı; referans katman durumu belgede doğru yazılır
- Durum: `open`

### REG-001 — Tarihsel PASS senaryolarının regression koşusu

- Task ID: `REG-001`
- İlgili faz: 23
- Öncelik: P0
- Görev adı: Tarihsel PASS senaryolarının regression koşusu
- Mevcut sorun: Düzeltmeler PASS senaryolarını bozabilir. P6-03/05/06 ve P7-01…07 özellikle korunmalıdır. Faz 23 ilk entegrasyon değildir; her faz kendi regression’ını taşır. Bu görev tam listeyi tek yerde tutar.
- Yapılması gereken değişiklik: Yukarıdaki korunacak PASS listesi, ilgili düzeltmelerden sonra yeniden koşulur. Senaryo silinmez.
- Bağımlılıklar: `P1-002`, `P2-001`, `P2-002`, `P2-003`, `POL-001`, `MEM-002`, `MEM-003`, `EXE-001`, `T10-001`, `T10-002`, `T10-003`, `BRW-001`
- Değişmesi beklenen dosyalar: canlı kayıt
- Eklenecek testler: listelenen PASS kimliklerinin regression seti
- Gerçek kullanıcı senaryoları: P6-03, P6-05, P6-06, P7-01 … P7-07 ve diğer korunacak PASS’ler
- Beklenen bağımsız kanıt: her senaryo için sistem durumu veya evidence
- Kabul kriteri: önceki PASS’ler kaybolmaz; bir PASS faz kapanışı değildir
- Durum: `open`

### INT-001 — Her fazın kendi entegrasyonunu kapatması

- Task ID: `INT-001`
- İlgili faz: 23
- Öncelik: P1
- Görev adı: Her fazın kendi entegrasyonunu kapatması
- Mevcut sorun: Eski Faz 23 ilk birleştirme yeri gibi durur. Faz 8 kabul edilmeden Faz 9–11 geliştirilmiş ve canlı denenmiştir. Entegrasyonun Faz 23’e bırakılması bağımlılıkları gizler.
- Yapılması gereken değişiklik: Her faz kendi Core/Policy/Memory/Verification bağını kapatır. Faz 23 tüm sistemi birlikte kabul eder. Faz 12 başlatılmaz. Faz 9 yeni özellik implementasyonu bu belgede başlatılmaz; açıklar kapatılır.
- Bağımlılıklar: `REG-001`, `P8-002`, `LRN-001`
- Değişmesi beklenen dosyalar: `docs/ROADMAP.md`
- Eklenecek testler: fazlar arası contract; Faz 23 uçtan uca
- Gerçek kullanıcı senaryoları: bellek + araç + verification + öğrenme içeren tek kullanıcı hedefi
- Beklenen bağımsız kanıt: tek görevde retrieval, policy, execution, verification, experience
- Kabul kriteri: Faz 23 öncesi her tamamlanan faz kendi bağını kanıtlar
- Durum: `open`

### P12-001 — Faz 12’nin başlatılmaması

- Task ID: `P12-001`
- İlgili faz: 12
- Öncelik: P2
- Görev adı: Faz 12’nin başlatılmaması
- Mevcut sorun: GUI mouse/klavye yoktur. Salt okunur gözlem Faz 8’dedir. Faz 12 planlıdır ve başlatılmamıştır.
- Yapılması gereken değişiklik: Faz 8, 9, 10 ve 11 kabul boşlukları kapanmadan Faz 12 implementasyonu başlamaz. Bu backlog Faz 12 kodu yazmaz.
- Bağımlılıklar: `P8-002`, `BRW-001`, `T10-001`
- Değişmesi beklenen dosyalar: yok
- Eklenecek testler: yok
- Gerçek kullanıcı senaryoları: yok
- Beklenen bağımsız kanıt: depoda GUI kontrol adaptörü yoktur
- Kabul kriteri: Faz 12 `not_started` kalır
- Durum: `open`

## Öncelik özeti

Aşağıdaki sayım bu belgedeki görev başlıklarına göredir.

| Öncelik | Görevler |
| --- | --- |
| P0 | ARCH-001, ARCH-002, ARCH-003, TEST-001, TEST-002, TEST-003, P1-001, P1-002, LOOP-001, LOOP-002, LOOP-003, LOOP-004, P2-001, P2-002, P2-003, MEM-001, MEM-002, MEM-003, MEM-004, MEM-005, MEM-006, LRN-001, POL-001, POL-002, P8-001, P8-002, P8-003, P8-004, P8-005, EXE-001, T10-001, T10-002, T10-003, BRW-001, REG-001 |
| P1 | P0-001, P0-002, LOOP-005, LRN-002, POL-003, EXE-002, CAP-001, P55-001, INT-001 |
| P2 | UNK-001, P12-001 |

## Sonraki izin verilen iş

Bu belge görev listesidir. Kendiliğinden sonraki faza geçilmez. Kod geliştirmeye bu denetim görevinde başlanmaz. İlk uygulama işi, kullanıcı ayrıca istemedikçe başlamaz. Başlanırsa sıra: `ARCH-002` sözleşmesinin kodda kapatılması değil; önce kullanıcı onayı. Mimari belgeler bu denetimde güncellenmiştir.
