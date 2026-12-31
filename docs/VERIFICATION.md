# MARATON Doğrulama

Durum sözlüğü: `implemented`, `tested`, `live_verified`, `not_implemented`.

Bir işlem, model tamamlandığını söyledi diye başarılı kabul edilmez. Sonucu ayrı Verification Engine doğrular.

Rust `maraton-verification`: `implemented`, `tested`. Python `src/maraton/verify`: `not_implemented`. Canlı araç çıktısıyla doğrulama: `live_verified` değil.

## Temel ayrım

| Alan | Anlam |
| --- | --- |
| `completion_claim` | Model görevin tamamlandığını iddia etti |
| `verified_success` | Verification Engine yeterli bağımsız kanıtla başarıyı doğruladı |

Model cevabı `verified_success` değerini değiştiremez. Kanıt yoksa `Verified` üretilmez.

## Durumlar

| Durum | Anlam |
| --- | --- |
| `Verified` | Kurallar ve bütünlüğü sağlam kanıtlar yeterli |
| `Failed` | Kanıt var ama beklenen koşul sağlanmadı; dosya yok veya hash yanlış |
| `InsufficientEvidence` | İddia var, doğrulama kuralı veya kanıt yok |
| `NotImplemented` | İlgili canlı collector bu fazda yok |
| `Error` | Kontrol sırasında sistem/IO hatası |

Bu durumlar birbirinin yerine kullanılmaz. `Error` başarı sayılmaz.

## Evidence modeli

Her kayıt: `evidence_id`, `task_id`, `evidence_type`, `source`, `collected_at`, `content` veya `content_ref`, `content_hash`, `metadata`, `collector_id`, `integrity_status`.

Bütünlük SHA-256 ile kontrol edilir. UTF-8 dosya içeriği `content` alanında, ikili dosya `content_ref` ile scope içindeki yolda saklanır. Mükerrer kayıt `(task_id, evidence_type, content_hash, source)` ile reddedilir. Hassas içerik loglanmaz.

Güvenilir collector kimlikleri:

- `file-evidence-collector`
- `stored-command-evidence`
- `stored-browser-evidence`
- `stored-gui-evidence`

`model`, `llm` ve `assistant` kaynakları collector kimliği güvenilir olsa bile reddedilir.

## Collector durumu

| Collector | Bu faz | Durum |
| --- | --- | --- |
| File Evidence Collector | Scope içi dosya okur, hash üretir | implemented, tested |
| Command/Process | Yalnızca önceden saklanmış çıktıyı değerlendirir; shell yok | implemented (interface + stored evidence), tested |
| Browser | Model ve interface hazır; Firefox açılmaz | not_implemented (canlı) |
| GUI | Screenshot/window/UI modelleri hazır; girdi kontrolü yok | not_implemented (canlı) |

Desteklenmeyen canlı collector `Verified` döndürmez. `NotImplemented` döner.

## Kurallar

Core, doğrulama kuralını model metninden almaz. `VerificationRule` beklenen hash, içerik, exit code veya URL gibi açık koşullar taşır. Çelişkili kanıt `Verified` olmaz.

## Kalıcı saklama

Kanıtlar Memory SQLite dosyasına yazılmaz. Ayrı depo:

`{root}/evidence/index/maraton_evidence.sqlite3`

Migration tablosu vardır. Memory şema sürümü 1 ve mevcut `memories` tabloları değişmez. Böylece Memory Engine tek yazıcı kalır. Evidence yazıcısı yalnızca EvidenceStore'dur.

Şema migration'ı tek transaction içindedir. Restart sonrası kayıtlar okunabilir. Durum: `implemented`, `tested`.

## Audit

Verification audit olayları: başlatıldı, kanıt toplandı, kanıt reddedildi, hash kontrolü, başarılı, başarısız, yetersiz kanıt, hata.

Kayıtlar EvidenceStore içindedir. Model bunları değiştiremez.

## Core akışı

1. Model final answer üretir.
2. Core `completion_claim=true` kaydeder.
3. Core `VerificationRequest` oluşturur. Kurallar görev üzerinde Core tarafından tutulur.
4. Engine kanıtları değerlendirir.
5. Sonuç Core'a döner.
6. `verified_success` yalnızca `Verified` ise true olur.

Kanıtsız Agent Loop görevi `Completed` kalır; bu model cevabıdır, doğrulanmış başarı değildir.

## Bilinçli olarak yok

- Gerçek tool execution
- Terminal komutu çalıştırma
- Browser açma
- GUI kontrolü
- Kanıtsız `Verified`
- Sahte collector başarısı
