# MARATON Bellek Tasarımı

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

MARATON'un kendi belleği birincil veri kaynağıdır. Ana depo SQLite'tır. Letta bağdaştırıcısı yoktur.

Üretim bellek yolu Rust `maraton-memory` ve MemoryHub'dır. Python Memory Engine referans uygulamadır ve aynı şemayı okur. İki motor aynı dosyaya eşzamanlı yazmamalıdır. Bu fazda tek yazıcı kuralı geçerlidir. Mevcut veritabanı silinmedi.

Rutin okuma, yazma, arama ve güncelleme kullanıcı onayı istemez. Onay, yüksek etkili araç işlemleri içindir.

## Yedi kategori

| Kategori | İçerik | Taşınabilir | Durum |
| --- | --- | --- | --- |
| `user` | Tercihler, çalışma biçimi, kullanıcı bilgisi | evet | verified |
| `machine` | Donanım, OS, kurulu araçlar, makine ayarları | hayır | verified |
| `experience` | Başarı, başarısızlık, hata, çözüm, çıkarım | evet | verified |
| `task` | Hedef, plan, durum, sonuç, kanıt | evet | verified |
| `tool` | Yetenek, kullanım, sorun, performans | evet | verified |
| `skill` | Prosedür, koşul, doğrulama, sürüm | evet | verified |
| `project` | Hedef, mimari karar, bağlam, geçmiş | evet | verified |

Kategoriler aynı veritabanında `category` alanı ile ayrılır. User ve machine kayıtları birbirine yazılmaz.

## Kayıt alanları

`memory_id`, `category`, `title`, `content`, `tags`, `source`, `confidence`, `created_at`, `updated_at`, `last_accessed_at`, `access_count`, `importance`, `status`, `version`, `metadata`.

Kurallar:

- `memory_id` benzersizdir.
- Tarihler UTC ISO 8601'dir.
- `confidence` 0.0–1.0 arasındadır.
- `importance` 0–100 arasındadır.
- `status`: `active`, `archived`, `deleted`.
- Güncelleme `version` artırır.
- Geçmiş sürümler `rollback_memory` ile geri alınır.

Durum: `verified`.

## Depolama

```text
data/memory/
  user/ machine/ experience/ task/ tool/ skill/ project/
  index/maraton_memory.sqlite3
```

SQLite ayarları: WAL, foreign keys, transaction, indeksler, migration tablosu.

Arama SQLite FTS5 iledir. FTS5 yoksa motor açık hata verir.

Rust motoru `rusqlite` bundled SQLite kullanır. WAL, foreign keys, FTS5 ve Python şema sürümü 1 korunur. Rust, Python'un yazdığı geçici veritabanını okuyabilir.

Markdown dışa aktarma bu fazda yoktur. JSON export vardır.

Git bellek sürümlemesi: `not_implemented`. SQLite sürüm geçmişi: `verified`.

## İşlemler

| İşlem | Durum |
| --- | --- |
| `create_memory` | verified |
| `get_memory` | verified |
| `update_memory` | verified |
| `archive_memory` | verified |
| `restore_memory` | verified |
| `delete_memory` (soft delete) | verified |
| `search_memory` | verified |
| `list_memories` | verified |
| `get_memory_history` | verified |
| `rollback_memory` | verified |
| `export_memories` | verified |
| `import_memories` | verified |
| Kalıcı fiziksel silme | not_implemented |

Arama: kategori, etiket, durum, metin, önem/güven/erişim/güncelleme sıralaması, limit ve offset. Sonuçlar özet döndürür.

Rust Memory Engine `create_memory`, `update_memory`, `search_memory` ve `record_experience_failure` çağrılarını sırasıyla `CreateMemory`, `UpdateMemory`, `SearchMemory` ve `ExperienceFailure` istek yapılarıyla alır. Python API aynı alanları anahtar kelime argümanı olarak korur.

## Deneyim ve skill

Başarısız görev deneyimi hata, araçlar, neden, denenen çözüm, sonuç ve çıkarım kaydeder. Başarı deneyimi yalnızca `verified_success=true` olduğunda yazılır. Doğrulanmamış `Completed` başarı kaydı üretmez.

Deneyim otomatik doğrulanmış skill olmaz.

Skill yaşam döngüsü: `candidate` → `testing` → `verified` → `active` → `deprecated`.

Test edilmemiş skill `active` olamaz. `verified` için test kanıtı gerekir.

Kod üretip çalıştıran skill sistemi: `not_implemented`.

## Export / import

Export JSON'dur, şema sürümü ve SHA-256 manifest içerir. `machine` varsayılan olarak dışarı çıkmaz.

Import şema ve hash doğrular, bozuk kaydı reddeder, aynı `memory_id` üzerine yazmaz, çakışmayı raporlar, transaction kullanır, dry-run destekler.

Otomatik senkronizasyon: `not_implemented`.

## Güvenlik

Parametreli SQL, path doğrulama, JSON boyut sınırı, geçersiz kategori/metadata reddi, bütünlük kontrolü uygulanır.

Kesin sır kalıpları kaydedilmez. Belirsiz eşleşme `sensitivity=uncertain` olarak işaretlenir; kesin sır sayılmaz.

## Tutarlılık

Yazma, sürüm kaydı ve FTS güncellemesi aynı transaction içindedir. Import hata verirse mevcut kayıtlar korunur.

Çökme sonrası FTS yeniden kurulum aracı: `not_implemented`.
