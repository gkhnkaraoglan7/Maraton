# MARATON Güvenlik

Durum alanları `docs/ROADMAP.md` sözlüğüne uyar. Eski `verified` sözcüğü faz kabulü değildir. Politika değerleri `config/policy.toml` içindedir ve gevşetilmez.

Üretim güvenlik kapısı Rust `maraton-policy` ve Rust Gateway’dir. Python Policy Engine referans uygulamadır. `python -m maraton` karar vermez.

## Tek karar merkezi

Policy Engine tek güvenlik karar merkezidir.

Model risk seviyesini, izni, onayı, `enabled` değerini veya `verified_success` değerini değiştiremez. Gateway atlanamaz. Executor yalnızca Policy allow sonrası çalışır. Öğrenme sistemi Policy Engine’i değiştiremez. Yeni skill ve araç doğrulanmadan etkinleşemez.

Kontrol sırası:

1. Araç tanımlı mı?
2. Araç etkin mi?
3. Risk seviyesi geçerli mi?
4. Gerekli izinler var mı?
5. Risk sınıfı açık mı?
6. Onay gerekiyor mu?
7. Çağrı politika kapsamında mı?

Bilinmeyen, kapalı veya eksik izin `deny` olur.

## Risk sınıfları

| Sınıf | Varsayılan | Onay |
| --- | --- | --- |
| `observation` | açık | gerekmez |
| `project_change` | açık sınıf; yazma araçları varsayılan kapalı | mevcut dosyada gerekmez; önizleme gerekir |
| `system_change` | kapalı | gerekir |
| `host_control` | kapalı | gerekir |
| `external_effect` | kapalı | gerekir |
| `destructive` | kapalı | gerekir; önizleme zorunlu |
| `browser_interaction` | açık | gerekir |

Rutin düşük riskli observation ve rutin bellek işlemi gereksiz onay istemez. Destructive, system change, host control, external effect ve browser interaction koruması durur.

## Onay

Onay `tool_id`, `arguments_hash`, süre ve tek kullanıma bağlıdır. Argüman değişirse onay geçersizdir. Süre dolunca deny olur.

HEAD’de onay doğrulama modeli ve CLI bileti vardır. Gerçek kullanıcı onay arayüzü yoktur.

`AwaitingApproval` yalnızca model onaylı aracı çağırınca oluşur. P4-06’da model `browser.click` çağırmadı; canlı onay tetiklenmedi. Modelin “tıklayayım mı?” demesi onay değildir.

## Dosya ve terminal

`project_change` proje köküyle sınırlıdır. Path traversal, symlink, hard link ve mount geçişi reddedilir. Yazma önizlemesiz handler çalıştırmaz. Silme varsayılan deny’dir.

Terminal serbest shell çalıştırmaz. Timeout ve iptalde süreç grubu sonlandırılır.

HEAD `--grant-tool` yazma aracını açabilir. Grant, eksik `project` iznini kendiliğinden tamamlamaz. Bu, canlı yazma görevlerini gizledi. Güvenlik düzeltmesi varsayılan kapalı duruşu kaldırmaz.

## Browser ve GUI

İzole Firefox profili. localhost, loopback ve özel ağ varsayılan kapalıdır. Sayfa metni güvenilmeyen veridir. Upload/download `external_effect` ve deny’dir.

GUI gözlemi Faz 8 salt okunur collector/broker sınırındadır. Ayrı UID, boş allowlist fail-closed, memfd seal ve fail-closed collect durur. Mouse/klavye Faz 12’dir. Faz 8 ürün kodu bu denetimde değişmez.

## Model ve bellek

Model doğrudan araç çalıştıramaz. Katalog Policy ile süzülür. Fallback ve bulut yasaktır. Üretim Core çalışma sırasında başka modele geçemez.

Bellek parametreli SQL, path ve sır kontrollerini korur. Rutin bellek yazma yüksek risk onayı istemez. Model bellek kaydıyla Policy’yi değiştiremez. Başarısız deneyim doğrulanmış gerçek olamaz.

## Öğrenme ve kendi kendini geliştirme

Öğrenme kaydı Policy’yi, risk sınıfını veya approval kuralını değiştiremez. Skill/Tool Creator çıktısı test ve Verification olmadan production’a açılmaz. Faz 19 kod değişikliği sandbox, test, güvenlik denetimi ve rollback ister. Öğrenilen ders hemen kaynak ağaca yazılmaz.

## HEAD durum özeti

| Alan | Değer |
| --- | --- |
| Policy `code_status` | implemented |
| `unit_test_status` | passed |
| `integration_test_status` | passed |
| `live_qwen_status` | failed |
| `independent_evidence_status` | recorded |
| `acceptance_status` | not_accepted |

Canlı deny (P4-05) durdu. Canlı onay (P4-06) tetiklenmedi. Host control kapalıdır.
