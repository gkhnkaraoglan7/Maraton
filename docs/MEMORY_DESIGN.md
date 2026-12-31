# MARATON Bellek Tasarımı

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

MARATON'un kendi belleği birincil veri kaynağıdır. Letta veya başka bir dış bellek, kullanılırsa, bağdaştırıcı olur. Kaynak yine MARATON kayıtlarıdır.

Bellek motoru bu fazda uygulanmamıştır. Durum: `not_implemented`.

Dizinler oluşturulmuştur:

- `data/memory/`
- `data/tasks/`
- `data/skills/`

Durum: `implemented` (yalnızca dizin).

## Yedi kategori

| Kategori | İçerik | Durum |
| --- | --- | --- |
| `user` | Kullanıcı tercihleri ve kısıtları | planned |
| `machine` | Bu bilgisayarın doğrulanmış gerçekleri | planned |
| `experience` | Başarı ve başarısızlık dersleri | planned |
| `task` | Açık ve kapanmış görev durumu | planned |
| `tool` | Araç kullanım gözlemleri | planned |
| `skill` | Test edilip doğrulanmış yordamlar | planned |
| `project` | Belirli proje bağlamı | planned |

Bir kayıt yanlış kategoriye yazılmaz. Kullanıcı belleği ile makine belleği ayrıdır.

## Depolama yaklaşımı

Planlanan depolama:

- Kayıtlar Markdown veya JSON dosyalarıdır.
- `data/memory/` bir Git deposu olarak sürümlenir.
- Arama SQLite FTS5 ile yapılır.
- İkinci bir gömme modeli ilk tasarımda yoktur.

Git deposu bellek için bu fazda başlatılmamıştır. Proje kökünde yerel Git vardır; bellek Git'i ayrı ve sonraki fazdadır. SQLite dosyası oluşturulmamıştır.

Her kayıt en az şu alanları taşır:

- `id`
- `store`
- `title`
- `body`
- `status`
- `version`
- `source_task`
- `created_at`
- `updated_at`

`status` değerleri: `draft`, `active`, `retired`.

## İşlemler

| İşlem | Planlanan yöntem | Durum |
| --- | --- | --- |
| Yazma | Yeni dosya, Git commit, FTS güncellemesi | planned |
| Güncelleme | Yeni sürüm; eski içerik Git geçmişinde kalır | planned |
| Silme | Önce yumuşak silme; kalıcı silme ayrı onay | planned |
| Arama | FTS5, ardından kategori ve etiket süzgeci | planned |
| Sürümleme | Git commit | planned |
| Geri alma | Belirli commit'e dönüş | planned |

Model bellek dosyalarını doğrudan değiştirmez. Bellek araçları politika ve şema kontrolünden geçer. Durum: `planned`.

## Tutarlılık

Git ve SQLite birlikte güncellenirken tek bir işlem kimliği kullanılır.

Planlanan sıra:

1. İşlem günlüğüne niyet yazılır.
2. Dosya yazılır.
3. Git commit alınır.
4. SQLite FTS güncellenir.
5. İşlem tamamlandı olarak işaretlenir.

Herhangi bir adım başarısız olursa işlem tamamlanmış sayılmaz. Arama dizini, dosya içeriğinden yeniden kurulabilir olmalıdır.

## Hata durumunda geri alma

- Commit alınmadan önceki dosya değişikliği geri alınır.
- Commit alındıktan sonra FTS yazılamazsa indeks yeniden kurulur.
- Yarım kalan işlem `recovery` durumunda bırakılır.
- Geri alma denetim kaydına yazılır.

Bu mekanizma: `not_implemented`.

## Yeniden başlatma sonrası kurtarma

Süreç çökerse:

1. Tamamlanmamış bellek işlemleri günlükten okunur.
2. Dosya, Git ve FTS durumu karşılaştırılır.
3. Eksik indeks yeniden kurulur.
4. Tutarsız işlem kullanıcıya veya Core'a `needs_review` olarak bildirilir.
5. Açık görevler `data/tasks/` kayıtlarından yüklenir.

Kurtarma motoru: `not_implemented`.

## Öğrenme ile ilişki

Bellek güncellemesi kayıt yazmaktır. Model eğitimi ağırlık değiştirmektir. İkisi aynı işlem değildir.

Başarısız görevden çıkan deneyim önce `draft` olur. Doğrulanmadan beceri olarak açılamaz. Durum: `planned`.
