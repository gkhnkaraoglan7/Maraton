# MARATON Güvenlik

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Politika değerleri `config/policy.toml` içindedir. Policy Engine yürütmesi yoktur. Durum: `not_implemented`.

## Merkezi politika

Her araç çağrısı çalıştırılmadan önce Policy Engine tarafından değerlendirilmelidir. Durum: `planned`.

Zorunlu kontroller:

- Modelin ürettiği komut doğrudan çalıştırılamaz.
- Araç çağrısının şeması doğrulanır.
- Araç kayıtlı ve etkin olmalıdır.
- İzinler ve risk seviyesi kontrol edilir.
- Onay gerektiren işlem onay alınmadan çalıştırılamaz.
- Güvenlik kontrolünü atlayan ikinci bir yürütme yolu olamaz.

Bu kontrollerin kodu yoktur. Sözleşme olarak belgelenmiştir.

## Risk sınıfları

| Sıra | Sınıf | Varsayılan | Onay |
| --- | --- | --- | --- |
| 1 | `observation` | açık | gerekmez |
| 2 | `project_change` | açık | önizleme gerekir |
| 3 | `system_change` | kapalı | gerekir |
| 4 | `host_control` | kapalı | gerekir |
| 5 | `external_effect` | kapalı | gerekir |
| 6 | `destructive` | kapalı | gerekir, önizleme zorunlu |

Host kontrolü, sistem değişikliği, dış dünyada etki ve yıkıcı işlemler varsayılan olarak onay gerektirir. Yapılandırma durumu: `implemented`. Çalışma zamanı zorlaması: `not_implemented`.

Bilinmeyen, kayıtsız veya kapalı araçlar reddedilir. Yapılandırma: `unknown_tools = "deny"`.

## Onay

- Onay süresi dolarsa işlem reddedilir.
- Onay, istenen araç ve argümanlarla sınırlıdır.
- Onay ekranı işlem önizlemesi göstermelidir.
- Host kontrolü ayrıca kullanıcı oturum izni ister.

Onay arayüzü: `not_implemented`.

## Araç güvenliği

- Araçlar yalnızca Tool Registry üzerinden çağrılır.
- Yeni araç, test ve onay bitene kadar kapalı kalır.
- Araç kendi başına kabuk, ağ veya host girişi açamaz.
- Alt ajan doğrudan sistem komutu çalıştırarak politikayı atlayamaz.

Durum: `planned`.

## API güvenliği

API ileride yalnızca `127.0.0.1` üzerinde dinleyecektir. Yapılandırma: `implemented`. Sunucu: `not_implemented`.

Localhost tek başına güvenlik sınırı değildir. Mimari şunları zorunlu kılar:

- kimlik doğrulama
- istek doğrulama
- yetki kontrolü
- hassas işlemlerde onay

`config/maraton.toml` içinde `auth_required = true` yazılmıştır. Kimlik doğrulama kodu yoktur. Durum: `planned`.

## Denetim, önizleme, geri alma

| Özellik | Durum |
| --- | --- |
| Denetim kaydı dizini `data/audit/` | implemented |
| Denetim kaydı yazımı | not_implemented |
| İşlem önizlemesi | not_implemented |
| Proje dosyası geri alma | planned |
| Host GUI için genel geri alma | yok; host işlemleri küçük adımlı olmalıdır |

## Yeniden deneme güvenliği

- Zaman aşımına uğrayan araç otomatik tekrar çalıştırılmaz.
- Tekrar öncesi yan etki ve idempotency kontrol edilir.
- Belirsiz sonuçta önce mevcut durum doğrulanır.
- Çökme sonrası açık görevler kurtarılabilir olmalıdır.
- Aynı yan etkiyi iki kez üretebilecek kontrolsüz retry yasaktır.

`config/models.toml` içinde `retry_on_timeout = false` ve `retry_tool_side_effects = false` yazılmıştır. Yürütücü: `not_implemented`.
