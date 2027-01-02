# MARATON – Nihai Ana Geliştirme Yol Haritası

Bu belge, 2027-01-01 mimari denetimi sonrası faz sözleşmesidir. Faz numaraları 0–25 arasında korunur. Bir özelliğin belgede yazması, o özelliğin uygulandığı anlamına gelmez.

Denetim tabanı: GitHub HEAD `4def833ffb8c1f3c399a6bd3c4c70774962a7259`. Tarihsel canlı rapor: `docs/PHASE_0_11_LIVE_TASK_VERIFICATION.md`. Faz 8 dondurma: `docs/phase8-freeze/`. Görev listesi: `docs/IMPLEMENTATION_BACKLOG.md`.

Çalışma ağacında HEAD üzerinde commit edilmemiş Agent Loop değişiklikleri vardır. Bu yol haritasındaki durum tablosu **HEAD `4def833`** davranışına göredir. Commit edilmemiş yama `implemented` kapanışı, `live_verified` veya `accepted` değildir.

## Durum sözlüğü

Kod, test, canlı Qwen, bağımsız kanıt ve kabul ayrı alanlardır. `implemented`, `tested`, `live_verified` ve `accepted` birbirinin yerine kullanılmaz.

| Alan | Anlam |
| --- | --- |
| `code_status` | Üretim kodu: `not_started`, `partial`, `implemented` |
| `unit_test_status` | Birim test: `not_run`, `partial`, `passed`, `failed` |
| `integration_test_status` | Bütünleşme test: `not_run`, `partial`, `passed`, `failed` |
| `live_qwen_status` | Gerçek yerel Qwen: `not_run`, `attempted`, `failed`, `passed_not_closed` |
| `independent_evidence_status` | Bağımsız kanıt: `none`, `recorded`, `insufficient`, `replay_required`, `replayed` |
| `acceptance_status` | Kabul: `not_accepted`, `accepted` |

Canlı senaryonun bir kez geçmesi `live_verified` kapanışı değildir. Bu yol haritasında hiçbir faz `live_verified` veya `accepted` değildir. Eski belgelerdeki `verified` sözcüğü Python güvenlik katmanının önceki kaydıdır; faz kabulü değildir.

## Zorunlu kabul standardı

Her faz için yalnızca unit veya integration test yeterli değildir. Zorunlu maddeler:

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

Öğrenme kanıtında ilk görev ölçülür, deneyim kaydedilir, ikinci görev ayrı süreçte başlar, hafızadan alma gösterilir, davranış farkı ölçülür ve başarı bağımsız doğrulanır. Modelin “önceki deneyimimi kullandım” demesi kanıt değildir.

## Hedef görev döngüsü

```text
User Goal
→ Core Task Lifecycle
→ Memory / Experience Retrieval
→ Qwen Reasoning and Planning
→ Capability Discovery
→ Policy / Approval
→ Tool Execution
→ Observation
→ Independent Verification
→ Reflection and Error Analysis
→ Experience Memory Update
→ Retry or Final Result
```

- Model akıl yürütür.
- Core görev yaşam döngüsünü, araç güvenliğini, izinleri, doğrulamayı ve kaynakları yönetir.
- Memory geçmiş deneyimleri saklar ve sunar.
- Verification gerçek sonucu denetler.
- Learning deneyimlerden ders çıkarır.
- Policy güvenlik sınırlarını korur.
- Skill ve Tool Creator yeni yetenekleri doğrulanmadan etkinleştirmez.

Python veya Rust, kullanıcı niyetini sabit kurallarla önceden çözüp Qwen’i devre dışı bırakmaz. Her uygulama adına özel çözücü yazılmaz.

Öğrenme ilk günden vardır. Faz 17 öğrenmenin ilk kez eklendiği yer değildir. Faz 5 ve Faz 7 temel öğrenme döngüsünü taşır. Faz 17 ileri değerlendirme ve iyileştirmedir.

Faz 23 ilk entegrasyon aşaması değildir. Her faz kendi entegrasyonunu kapatır. Faz 23 tüm sistemi birlikte kabul eder.

Öğrenilen ders hemen kaynak kodu değiştirmez. Önce deneyim kaydı, sonra test edilmiş skill, kaynak değişikliği ise Faz 19 sandbox ve rollback sürecidir.

## Faz sorumlulukları

### Faz 0 – Ortam envanteri ve tekrarlanabilir ölçüm

Önkoşul: yok.  
Sorumluluk: donanım, runtime, crate, model ve servis envanterini tekrarlanabilir ölçmek.  
Kabul: belge ile canlı ölçüm uyuşur; ölçüm iki kez aynı sonucu verir; gerçek depo kökü kullanılır.  
HEAD durumu: envanter belgesi vardır; 1 Ocak 2027 ölçümü belgeyle uyuşmaz; P0-06 fixture kökünde koştu. Tarihsel faz sonucu FAIL.

### Faz 1 – Gereksinimler ve gerçek görev/kabul senaryoları

Önkoşul: Faz 0 ölçümü.  
Sorumluluk: gerçek kullanıcı görevleri ve kabul senaryoları.  
Kabul: Qwen mevcut belgelerle gereksinim analizi yapar; 13 FAIL senaryosu izlenir.  
HEAD durumu: P1-01 ve P1-05 FAIL.

### Faz 2 – Nihai mimari, veri akışı ve güvenlik sözleşmeleri

Önkoşul: Faz 1 senaryoları.  
Sorumluluk: hedef döngü, bileşen sınırları, durum sözlüğü.  
Kabul: Qwen mimari belgeden veri akışını Gateway/Policy/Verification ile anlatır.  
HEAD durumu: P2-02, P2-03, P2-05 FAIL.

### Faz 3 – Rust Core ve temel görev/veri sözleşmeleri

Önkoşul: Faz 2 sözleşmesi.  
Sorumluluk: görev kimliği, durum makinesi, CLI JSON, çıkış kodları.  
Kabul: lifecycle ve sözleşme hataları canlı CLI’de durur.  
HEAD durumu: kod ve test vardır; tarihsel P3 senaryoları PASS, kapanış değil. Eski ROADMAP canlı sütunu “uygulanmadı” diyerek tarihsel raporla çelişiyordu.

### Faz 4 – Policy Engine ve gerçek onay mekanizması

Önkoşul: Faz 3.  
Sorumluluk: tek güvenlik kararı, deny, onay, registry.  
Kabul: riskli çağrı canlıda `AwaitingApproval` üretir; rutin işlem gereksiz onay istemez; model izni değiştiremez.  
HEAD durumu: deny canlıda denendi; P4-06 FAIL. Gerçek kullanıcı onay UI’si yoktur; CLI bileti vardır.

### Faz 4.1 – Dinamik araç ve yetenek keşfi

Önkoşul: Faz 4.  
Sorumluluk: Policy süzgeçli katalog; keşif yürütme izni değildir.  
Kabul: model gördüğü araçla Policy aynıdır; katalog context’i taşırmadan kullanılır.  
HEAD durumu: P41 senaryoları PASS, kapanış değil. Observe kataloğu 45 araçtır.

### Faz 5 – Üretim bellek CRUD, deneyim kayıtları ve model erişimi

Önkoşul: Faz 3, Faz 4.  
Sorumluluk: SQLite/FTS5 motoru **ve** Qwen’in üretim görevlerinde search/create/get/update/history kullanması; deneyim adayı ve doğrulanmış başarı kaydı.  
Kabul: P5-01 ve P5-04 canlı yazma/güncelleme; restart; Qwen seed’siz kayıt.  
HEAD durumu: motor CRUD vardır; üretim katalog yalnızca `memory.search` sunar. P5-01 ve P5-04 FAIL. Faz 13’ün gelişmiş konsolidasyonu bu faza yazılmaz.

### Faz 5.5 – Tek üretim altyapısı ve Python/Rust geçişinin tamamlanması

Önkoşul: Faz 3–5 üretim yolları.  
Sorumluluk: tek üretim karar yolu.  
Kabul: Python karar vermez; çift yazıcı yoktur; referans katman durumu doğru belgelenir.  
HEAD durumu: `python -m maraton` Rust CLI çalıştırır; Python Policy/Memory/Gateway referans olarak durur. `code_status=partial`.

### Faz 6 – ModelClient, tokenizer, bağlam ve çıktı yönetimi

Önkoşul: Faz 3, Faz 5.5.  
Sorumluluk: yerel Qwen3.5-9B, streaming, tool-call, tokenizer, compaction, çıktı tavanı.  
Kabul: kesik çıktı nihai cevap olmaz; araç JSON’u kırpmada bozulmaz; tokenizer üretim sığmasında kullanılır.  
HEAD durumu: bağlantı canlı denendi; `max_tokens=512`; kırpma 3600 karakter baş kesiti; P6 senaryoları PASS, kapanış değil.

### Faz 7 – Hafıza ve öğrenme entegre edilmiş merkezi Agent Loop

Önkoşul: Faz 4, 4.1, 5, 6.  
Sorumluluk: hedef döngü; bellek/deneyim getirme; tekrar ve tur sınırları; görev içi hata analizi; doğrulanmış öğrenme geri bildirimi.  
Kabul: Qwen sabit Python rotası olmadan planlar; önceki deneyim ayrı süreçte sonraki göreve girer; öğrenme Policy’yi değiştirmez.  
HEAD durumu: A–H ve P7 senaryoları PASS, kapanış değil. Üretim katalog bellek yazamaz. Öğrenme görev sonunda kısmi kayıttır. `max_turns=8`.

### Faz 8 – Independent Verification & Evidence Engine

Önkoşul: Faz 7 görev kaydı.  
Sorumluluk: bağımsız kanıt; `completion_claim` başarı değildir.  
Kabul: dondurulmuş kriterler; replay; verification sonucunun öğrenmeye bağlanması Core tarafında.  
HEAD durumu: kod/test donduruldu; bu makinede canlı kanıt kaydedildi; independently verified yok; `accepted` değil. Faz 8 ürün kodu bu denetimde değişmez. Aynı-makine replay önerisi: `docs/adr/ADR-0001-phase8-same-machine-replay.md`.

Faz 8 kabul edilmeden Faz 9–11 kodlanmış ve canlı denenmiştir. Bu, sonraki fazların `accepted` olduğu anlamına gelmez. Faz 9–11 kapanışı Faz 8 kabulüne bağlıdır.

### Faz 9 – Güvenli genel Tool Executor

Önkoşul: Faz 4, Faz 7, Faz 8 kanıt sözleşmesi.  
Sorumluluk: timeout, cancellation, audit, idempotency. Yeni Faz 9 özelliği bu denetimde başlatılmaz.  
Kabul: canlı timeout gerçekten oluşur; uçuştaki iptal timeout’tan ayrılır.  
HEAD durumu: executor kod/test vardır; P9-07 canlı FAIL.

### Faz 10 – Terminal ve Operating System Intelligence

Önkoşul: Faz 9.  
Sorumluluk: yapılandırılmış komut, proje dosyaları, süreç/uygulama gözlemi. Mevcut kod bu denetimde yeniden yazılmaz.  
Kabul: canlı yazma, düzenleme, dizin oluşturma; okuma regression.  
HEAD durumu: okuma PASS; T10-01, T10-04, T10-05 FAIL.

### Faz 11 – Browser Intelligence

Önkoşul: Faz 9, Faz 4 onay.  
Sorumluluk: Firefox yaşam döngüsü, görünür metin, localhost politikası. Mevcut kod bu denetimde yeniden yazılmaz.  
Kabul: T11-03 görünür metin; süreç ölümü toparlanır.  
HEAD durumu: birçok browser senaryosu PASS; T11-03 FAIL. Faz 12 başlatılmadı.

### Faz 12 – Computer Use & GUI Intelligence

Önkoşul: Faz 8 gözlem, Faz 9, Faz 11.  
Sorumluluk: mouse, klavye, GUI kontrol.  
Kabul: bağımsız GUI evidence ile doğrulanmış kontrol.  
HEAD durumu: `not_started`. Bu denetimde implementasyon başlamaz.

### Faz 13 – Advanced Memory Architecture

Önkoşul: Faz 5 üretim CRUD ve Faz 7 retrieval.  
Sorumluluk: konsolidasyon, kullanıcı/makine ayrımının ileri yönetimi, taşınabilirlik, çelişki, git benzeri geçmiş. Faz 5’teki CRUD ve temel deneyim kaydı burada tekrarlanmaz.  
Kabul: önceki deneyimden yararlanma; user/machine karışmaz.  
HEAD durumu: `not_started`. Git bellek `not_started`.

### Faz 14 – Skill Creator

Önkoşul: Faz 5, 7, 8, 13.  
Sorumluluk: eksik beceriyi tespit, aday skill, test, doğrulama, etkinleştirme. Policy ve Verification olmadan `active` olmaz.  
Kabul: bilinmeyen prosedür test edilip tekrar kullanılır.  
HEAD durumu: `not_started`. Kod çalıştıran skill sistemi yoktur.

### Faz 15 – Tool Creator

Önkoşul: Faz 4, 8, 9, 14.  
Sorumluluk: yeni araç tasarımı, şema, izole test, güvenlik, registry kaydı. Doğrulanmadan etkinleşmez. Öğrenme Policy’yi değiştirmez.  
Kabul: yeni araç test edilir ve kontrollü açılır.  
HEAD durumu: `not_started`.

### Faz 16 – Research & Knowledge Acquisition

Önkoşul: Faz 7, 11, 5.  
Sorumluluk: bilinmeyen teknolojiyi araştırma; siteye özel çözücü yok.  
Kabul: daha önce bilinmeyen teknoloji yeni görevde kullanılır.  
HEAD durumu: `not_started`.

### Faz 17 – Continuous Learning, Experience Evaluation and Improvement

Önkoşul: Faz 7 temel öğrenme döngüsü, Faz 8, Faz 13.  
Sorumluluk: öğrenmenin faydasını ölçmek, tekrarlanan hatayı değerlendirmek, skill/tool performansını iyileştirmek. Temel kayıt ve retrieval burada ilk kez eklenmez.  
Kabul: aynı görev ailesinde bağımsız ölçülmüş başarı veya verim artışı.  
HEAD durumu: `not_started` olarak ileri faz. Temel deneyim yazımı HEAD’de kısmen vardır; bu Faz 17 kabulü değildir.

### Faz 18 – Self-Analysis

Önkoşul: Faz 8, Faz 17.  
Sorumluluk: kendi mimari, kod, test ve borcunu analiz etmek.  
Kabul: analiz kanıta dayanır; kod değiştirmez.  
HEAD durumu: `not_started`.

### Faz 19 – Self-Development

Önkoşul: Faz 18, Faz 8, Faz 4.  
Sorumluluk: sandbox’ta kod değişikliği, test, güvenlik, rollback. Öğrenme kaydı tek başına kaynak değiştirmez.  
Kabul: iyileştirme kanıtlanır; başarısız değişiklik geri alınır.  
HEAD durumu: `not_started`.

### Faz 20 – Persistent Worker

Önkoşul: Faz 7, Faz 8.  
Sorumluluk: olay, zamanlama, kuyruk, restart sonrası devam.  
HEAD durumu: `not_started`.

### Faz 21 – Multi-Agent & Delegation

Önkoşul: Faz 7, Faz 20.  
Sorumluluk: Core yönetiminde kontrollü delegasyon.  
HEAD durumu: `not_started`. Harici ajanlar kapalıdır.

### Faz 22 – Multimodal Intelligence

Önkoşul: Faz 6, Faz 7.  
Sorumluluk: görüntü/ses; ana karar Core’da kalır.  
HEAD durumu: `not_started`.

### Faz 23 – Full System Integration and End-to-End Acceptance

Önkoşul: Faz 0–22 kendi entegrasyonlarını kapatmış olmalıdır.  
Sorumluluk: tüm sistemi birlikte kabul etmek. İlk entegrasyon yeri değildir.  
HEAD durumu: `not_started`.

### Faz 24 – Performance & Reliability

Önkoşul: Faz 23.  
Sorumluluk: kaynak, uzun süre, çökme, güvenlik yükü.  
HEAD durumu: `not_started`.

### Faz 25 – Comparative Benchmark

Önkoşul: Faz 23, Faz 24.  
Sorumluluk: Agent Zero, Letta, Hermes karşılaştırması. Test edilmeden üstünlük iddiası yoktur.  
HEAD durumu: `not_started`.

## Bağımlılık grafiği

```text
0 → 1 → 2 → 3 → 4 → 4.1
3 → 5 → 5.5
3 → 6
4 + 4.1 + 5 + 6 → 7
7 → 8
4 + 7 + 8 → 9
9 → 10
4 + 9 → 11
8 + 9 + 11 → 12
5 + 7 → 13
5 + 7 + 8 + 13 → 14
4 + 8 + 9 + 14 → 15
5 + 7 + 11 → 16
7 + 8 + 13 → 17
8 + 17 → 18
4 + 8 + 18 → 19
7 + 8 → 20
7 + 20 → 21
6 + 7 → 22
0..22 kendi entegrasyonu → 23
23 → 24 → 25
```

Faz 8 `accepted` olmadan Faz 9–11 `accepted` olamaz. Kodun daha önce yazılmış olması bu bağı kaldırmaz.

## Tarihsel 13 FAIL

P1-01, P1-05, P2-02, P2-03, P2-05, P4-06, P5-01, P5-04, P9-07, T10-01, T10-04, T10-05, T11-03. Karşılıklar `docs/IMPLEMENTATION_BACKLOG.md` içindedir.

## Nihai faz tablosu

Durumlar HEAD `4def833` içindir. Hiçbir satır `accepted` değildir.

| Faz | Önkoşul | code_status | unit_test_status | integration_test_status | live_qwen_status | independent_evidence_status | acceptance_status | Tamamlanmayan | Sonraki izin verilen iş |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | yok | implemented | partial | not_run | attempted | insufficient | not_accepted | envanter uyumsuz; P0-06 fixture | `P0-001`, `P0-002` |
| 1 | 0 | implemented | partial | not_run | failed | insufficient | not_accepted | P1-01, P1-05 | `P1-001`, `P1-002` |
| 2 | 1 | implemented | partial | not_run | failed | insufficient | not_accepted | P2-02, P2-03, P2-05 | `P2-001` … `P2-003` |
| 3 | 2 | implemented | passed | partial | passed_not_closed | recorded | not_accepted | kabul standardının kalan maddeleri | regression; kapanış yok |
| 4 | 3 | implemented | passed | passed | failed | recorded | not_accepted | P4-06 canlı onay | `POL-001` |
| 4.1 | 4 | implemented | passed | passed | passed_not_closed | recorded | not_accepted | katalog bütçesi; kapanış yok | `CAP-001` |
| 5 | 3, 4 | partial | passed | passed | failed | recorded | not_accepted | üretim CRUD yok; P5-01, P5-04 | `MEM-001` … `MEM-003` |
| 5.5 | 3–5 | partial | passed | partial | passed_not_closed | recorded | not_accepted | Python referans katman duruyor | `P55-001` |
| 6 | 3, 5.5 | implemented | passed | passed | passed_not_closed | recorded | not_accepted | token/kırpma; kapanış yok | `LOOP-001`, `LOOP-002`, `LOOP-005` |
| 7 | 4, 4.1, 5, 6 | partial | passed | passed | passed_not_closed | recorded | not_accepted | öğrenme döngüsü eksik; FAIL’ler loop’a bağlı | `LRN-001`, `LOOP-003`, `LOOP-004` |
| 8 | 7 | implemented | passed | passed | attempted | replay_required | not_accepted | satır 14, root, boş allowlist | `P8-001` … `P8-005`; ürün kodu dondurulmuş |
| 9 | 4, 7, 8 | implemented | passed | passed | failed | recorded | not_accepted | P9-07 canlı timeout | `EXE-001`; yeni Faz 9 özelliği yok |
| 10 | 9 | implemented | passed | passed | failed | recorded | not_accepted | T10-01, T10-04, T10-05 | `T10-001` … `T10-003`; kod yeniden yazılmaz |
| 11 | 4, 9 | implemented | passed | passed | failed | recorded | not_accepted | T11-03 | `BRW-001`; kod yeniden yazılmaz |
| 12 | 8, 9, 11 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlatılmaz |
| 13 | 5, 7 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | Faz 5 kapanmadan başlamaz |
| 14 | 5, 7, 8, 13 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 15 | 4, 8, 9, 14 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 16 | 5, 7, 11 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 17 | 7, 8, 13 | not_started | not_run | not_run | not_run | none | not_accepted | ileri öğrenme ölçümü | temel döngü Faz 7’dedir |
| 18 | 8, 17 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 19 | 4, 8, 18 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 20 | 7, 8 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 21 | 7, 20 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 22 | 6, 7 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 23 | 0–22 | not_started | not_run | not_run | not_run | none | not_accepted | tüm sistem kabulü | ilk entegrasyon değildir |
| 24 | 23 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |
| 25 | 23, 24 | not_started | not_run | not_run | not_run | none | not_accepted | tüm faz | başlamaz |

Bu denetim görevi kod geliştirmeye geçmez. Sonraki izin verilen iş, kullanıcı ayrıca istemedikçe belgelerde durur.
