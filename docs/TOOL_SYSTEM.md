# MARATON Araç Sistemi

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bütün araçlar merkezi Tool Registry üzerinden yönetilir. Registry: `verified`.

## Kayıt alanları

| Alan | Durum |
| --- | --- |
| `tool_id` | verified |
| `name` | verified |
| `description` | verified |
| `input_schema` | verified |
| `output_schema` | verified |
| `permissions` | verified |
| `risk_level` | verified |
| `timeout_seconds` | implemented |
| `enabled` | verified |
| `verification_method` | implemented |
| `idempotency_behavior` | verified |

`idempotency_behavior` değerleri: `idempotent`, `conditional`, `non_idempotent`. Geçersiz değer kayıtta reddedilir.

## Seçim kuralları

- Model yalnızca Policy Engine süzgecinden geçen araçları görebilir. Durum: `verified`.
- Kayıtta olmayan araç çağrılamaz. Durum: `verified`.
- Yeni araç varsayılan olarak `enabled = false` kalır. Durum: `verified`.
- Test araçları açıkça etkinleştirilebilir. Durum: `verified`.
- Aynı `tool_id` ikinci kez kaydedilemez. Durum: `verified`.
- Dönen tanımlar kopyadır; model tanımı değiştiremez. Durum: `verified`.
- Model araç listesine sahte kayıt ekleyemez. Durum: `verified`.
- Yeni araç eklemek merkezi politikayı değiştirmez. Durum: `implemented`.

## Şema doğrulama

Desteklenen alt küme: `type`, `properties`, `required`, `additionalProperties`, `enum`, `minimum`, `maximum`, `minLength`, `maxLength`, `items`.

Desteklenmeyen anahtar kayıtta hata verir. Boolean, integer sayılmaz. Durum: `verified`.

## Çağrı hattı

Karar girişi `ToolGateway.prepare_call`dır. Yürütme girişi `ToolGateway.invoke_call`dır. Ham `execute` yolu kapalıdır.

1. `tool_id` Registry'de aranır.
2. Araç etkinliği kontrol edilir.
3. Argümanlar doğrulanır.
4. Policy Engine çağrılır.
5. Onay gerekiyorsa onay kontrol edilir.
6. Son karar oluşturulur.

`prepare_call` araç fonksiyonunu çağırmaz. `invoke_call` Policy allow sonrası Executor'ı çalıştırır. Ham `execute` çağrılırsa hata verir. Alternatif doğrudan çağrı yolu yoktur. Executor'a modelin ham JSON'u veya serbest metni verilmez.

Gateway, keşif listesine bakarak izin vermez. Her çağrıda Policy Engine kararını yeniden kontrol eder.

Sonuç alanları: `status`, `tool_id`, `decision`, `reason`, `validated_arguments`, `approval_id`, `execution_performed`.

Hat durumu: karar ve hazırlık `verified`. Rust yürütme: `implemented`, `tested`. Canlı Qwen: `live_verified` değil.

Modelin ürettiği serbest metin komut olarak çalıştırılmaz. Durum: `verified`.

## Zaman aşımı ve idempotency

Tanım alanları kayıtta tutulur. Registry `timeout_seconds` Executor'da uygulanır. Timeout `timed_out`, iptal `cancelled` üretir. Idempotency anahtarı handler çalışmadan SQLite üzerinde rezerve edilir. `idempotent` ve `conditional` aynı doğrulanmış anahtarda başarılı sonucu tekrarlar, yarım veya belirsiz kaydı yeniden çalıştırmaz; `conditional` kayıt sözlüğündeki güvenli tekrar davranışıdır. `non_idempotent` belirsiz sonuçta otomatik tekrar yapmaz. Anahtar `task_id`, `tool_id` ve doğrulanmış argüman hash'inden oluşur. Durum: `implemented`, `tested`.

## Keşif

`list_enabled_for_model` yalnızca etkin kayıtları döndürür. Bu, model kataloğu değildir.

Model kataloğu `ToolGateway.list_tools_for_model` veya `discover_tools_for_model` ile üretilir. Süzgeç Policy Engine'dir:

- Registry'de yoksa gösterilmez.
- Devre dışıysa gösterilmez.
- Risk geçersizse gösterilmez.
- İzin eksikse gösterilmez.
- Policy Engine `deny` verirse gösterilmez.
- Kapalı risk sınıfları gösterilmez.

Modele sunulan alanlar: `tool_id`, `name`, `description`, `input_schema`.

**Keşif yürütme izni değildir.** Listelenen araç Gateway'de yeniden değerlendirilir. Listelenmeyen araç da Gateway'de reddedilir.

Durum: `verified`.

Core'un görev tavanına göre ek süzmesi: `not_implemented`.

## Bağdaştırıcılar

Dosya, terminal, tarayıcı ve host bağdaştırıcıları yoktur. Durum: `not_implemented`. Bu fazdaki gerçek handler'lar yan etkisiz test araçlarıdır. Executor ileride Terminal, Browser ve GUI adaptörlerine uygun arayüz taşır; bu adaptörler henüz yazılmamıştır.

`project_change` dosya araçları ileride proje kökü dışına çıkamaz. Bu gereksinim kayıtlıdır. Dosya aracı: `not_implemented`.
