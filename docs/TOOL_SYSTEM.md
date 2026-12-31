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

- Model yalnızca kayıtlı ve etkin araçları görebilir. Durum: `verified`.
- Kayıtta olmayan araç çağrılamaz. Durum: `verified`.
- Yeni araç varsayılan olarak `enabled = false` kalır. Durum: `verified`.
- Test araçları açıkça etkinleştirilebilir. Durum: `verified`.
- Aynı `tool_id` ikinci kez kaydedilemez. Durum: `verified`.
- Dönen tanımlar kopyadır; model tanımı değiştiremez. Durum: `verified`.
- Yeni araç eklemek merkezi politikayı değiştirmez. Durum: `implemented`.

## Şema doğrulama

Desteklenen alt küme: `type`, `properties`, `required`, `additionalProperties`, `enum`, `minimum`, `maximum`, `minLength`, `maxLength`, `items`.

Desteklenmeyen anahtar kayıtta hata verir. Boolean, integer sayılmaz. Durum: `verified`.

## Çağrı hattı

Tek giriş noktası `ToolGateway.prepare_call`dır.

1. `tool_id` Registry'de aranır.
2. Araç etkinliği kontrol edilir.
3. Argümanlar doğrulanır.
4. Policy Engine çağrılır.
5. Onay gerekiyorsa onay kontrol edilir.
6. Son karar oluşturulur.

Gateway bu fazda araç fonksiyonunu çağırmaz. `execute` yolu yoktur; çağrılırsa hata verir. Alternatif doğrudan çağrı yolu yoktur.

Sonuç alanları: `status`, `tool_id`, `decision`, `reason`, `validated_arguments`, `approval_id`, `execution_performed`.

Hat durumu: `verified` (karar ve hazırlık). Gerçek yürütme: `not_implemented`.

Modelin ürettiği serbest metin komut olarak çalıştırılmaz. Durum: `verified`.

## Zaman aşımı ve idempotency

Tanım alanları kayıtta tutulur. Zaman aşımına uğrayan aracın yeniden çalıştırılması bu fazda yoktur, çünkü yürütme yoktur. Durum: `planned`.

## Keşif

Etkin araç listesi Registry'den alınabilir. Core'un görev tavanına göre süzmesi: `not_implemented`.

## Bağdaştırıcılar

Dosya, terminal, tarayıcı ve host bağdaştırıcıları yoktur. Durum: `not_implemented`.

`project_change` dosya araçları ileride proje kökü dışına çıkamaz. Bu gereksinim kayıtlıdır. Dosya aracı: `not_implemented`.
