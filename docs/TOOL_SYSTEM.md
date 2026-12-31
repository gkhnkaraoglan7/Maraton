# MARATON Araç Sistemi

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bütün araçlar merkezi Tool Registry üzerinden yönetilir. Registry kodu: `not_implemented`. Paket dizini `src/maraton/tools/`: `implemented` (iskelet).

## Kayıt alanları

Her araç ileride şu bilgileri taşır:

| Alan | Anlam |
| --- | --- |
| `tool_id` | Benzersiz kimlik |
| `name` | Görünen ad |
| `description` | Modelin seçeceği açıklama |
| `input_schema` | Girdi JSON Schema |
| `output_schema` | Çıktı şeması; tasarımda yer alır |
| `permissions` | Gerekli izinler |
| `risk_level` | Altı risk sınıfından biri |
| `timeout` | Süre sınırı |
| `enabled` | Etkinlik |
| `verification_method` | Sonuç nasıl doğrulanır |
| `idempotency_behavior` | Tekrarın yan etkisi |

`output_schema` Faz 2 sözleşmesinde vardır ve kayıtta tutulacaktır.

## Seçim kuralları

- Model yalnızca kayıtlı ve etkin araçları seçebilir.
- Kayıtta olmayan araç çağrılamaz.
- Yeni araç, test ve onay bitene kadar `enabled = false` kalır.
- Yeni araç eklemek merkezi politikayı değiştirmez.
- Politika risk sınıfını okur. Araç kendini güvenli ilan edemez.

Durum: `planned`.

## Çağrı hattı

1. Model araç adı ve argüman üretir.
2. Ad kayıt defterinde aranır.
3. Araç yoksa veya kapalıysa çağrı reddedilir.
4. Argümanlar `input_schema` ile doğrulanır.
5. Policy Engine izin ve risk kontrolü yapar.
6. Onay gerekiyorsa yürütme bekler.
7. Araç kendi zaman aşımı ile çalışır.
8. Çıktı şeması kontrol edilir.
9. Verification kanıt ister.

Bu hat: `not_implemented`.

Modelin ürettiği serbest metin komut olarak çalıştırılmaz.

## Zaman aşımı ve idempotency

`idempotency_behavior` değerleri planı:

- `idempotent`: aynı çağrı sonucu değiştirmez; durum doğrulandıktan sonra tekrar düşünülebilir.
- `conditional`: tekrar ancak mevcut durum kontrolünden sonra.
- `non_idempotent`: otomatik tekrar yasaktır.

Zaman aşımı başarı sayılmaz. Zaman aşımından sonra araç kendiliğinden yeniden çalıştırılmaz. Önce yan etki ve gerçek durum doğrulanır.

Belirsiz sonuç `unknown` kalır. Core bu durumda yeni bir yan etki üretmeden Verification'ı çağırır.

Durum: `planned`.

## Keşif

Araç keşfi dinamik olacaktır. Core, görevin risk tavanına ve açık izinlere uyan araçların kısa listesini modele verir. Tam şema çağrı anında doğrulanır.

Durum: `planned`.

## Bağdaştırıcılar

Planlanan katmanlar ayrıdır:

- proje dosya sistemi
- proje terminali
- tarayıcı
- host ekranı
- host fare
- host klavye
- pencere keşfi
- izole konteyner masaüstü

Host katmanları varsayılan kapalıdır. Hiçbir bağdaştırıcı bu fazda yoktur. Durum: `not_implemented`.
