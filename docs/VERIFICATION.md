# MARATON Doğrulama

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bir işlem, model tamamlandığını söyledi diye başarılı kabul edilmez. Sonucu ayrı Verification modülü doğrular.

Modül kodu: `not_implemented`. Dizinler `data/evidence/` ve `data/tasks/`: `implemented` (yalnızca dizin).

## Görev kaydı

Her görev ileride şu alanları tutar:

| Alan | Anlam |
| --- | --- |
| `expected_result` | Önceden yazılmış beklenen sonuç |
| `actual_result` | Gözlenen sonuç |
| `verification_method` | Kullanılan doğrulama yöntemi |
| `evidence` | Kanıt kimlikleri |
| `status` | Görev durumu |

Doğrulama kanıtı yoksa görev başarılı işaretlenemez.

## Kanıt türleri

| İş türü | Kanıt |
| --- | --- |
| Dosya | İçerik karşılaştırması ve hash |
| Kod | Test çıkış kodu ve çıktı |
| Terminal | Çıkış kodu, çıktı, üretilen dosya |
| GUI | Ekran görüntüsü veya uygulama durumu |
| Tarayıcı | Adres, sayfa içeriği veya ekran |
| Harici ajan | Ajan çıktısı ve MARATON'un ayrı kontrolü |

Bu toplayıcılar: `not_implemented`.

## Görev durumları

Planlanan durumlar:

- `planned`
- `running`
- `awaiting_approval`
- `verifying`
- `success`
- `failed`
- `needs_review`
- `cancelled`
- `unknown`

`success` yalnızca Verification kanıtı yeterliyse yazılır. Kanıt eksik veya çelişkiliyse durum `failed` veya `needs_review` olur.

Model çıktısı `actual_result` yerine geçmez. Model metni, olsa olsa, iddia olarak saklanır.

## Bağımsızlık

Verification, Core'un başarı ilanına bağlı değildir. Core doğrulama kaydını okur. Kullanıcıya tamamlanma ancak bu kayıttan sonra bildirilir.

Harici ajan "bitti" dese de MARATON bunu kanıt saymaz.

Durum: `planned`.

## Belirsiz sonuç ve kurtarma

Araç zaman aşımına uğrar veya süreç çökerse:

1. Görev `unknown` veya `needs_review` olur.
2. Araç otomatik tekrarlanmaz.
3. Verification mevcut durumu okur.
4. Yan etki oluşmuşsa kayıt altına alınır.
5. Tekrar ancak idempotency ve politika izin verirse düşünülür.

Açık görev kayıtları yeniden başlatmadan sonra yüklenebilir olmalıdır. Kurtarma: `not_implemented`.

## Öğrenme bağlantısı

Başarısız doğrulama deneyim taslağı üretir. Taslak alanları:

- hata nedeni
- yanlış varsayım
- kullanılan araç
- başarısız adım
- doğru çözüm
- tekrar kullanılabilir deneyim

Beceri, test ve doğrulama kanıtı olmadan kullanılamaz. Durum: `planned`.
