# MARATON Bellek Tasarımı

Bu belge bellek motorunu, üretim Agent Loop erişimini ve öğrenme kaydı sözleşmesini ayırır. Durum alanları `docs/ROADMAP.md` sözlüğüne uyar. Eski `verified` sözcüğü faz kabulü değildir.

Üretim bellek yolu Rust `maraton-memory` ve MemoryHub’dır. Python Memory Engine referans uygulamadır. İki motor aynı dosyaya eşzamanlı yazmamalıdır. Tek yazıcı kuralı durur.

Rutin bellek okuma, yazma, arama ve güncelleme yüksek risk onayı istemez. Yüksek etkili araç işlemleri Policy’dedir.

## Faz ayrımı

Faz 5: SQLite/FTS5, yedi kategori, sürümleme, **üretim CRUD araçları**, deneyim kaydı ve model erişimi.  
Faz 13: gelişmiş konsolidasyon, taşınabilirlik, ileri çelişki yönetimi, dreaming benzeri arka plan. Faz 5 işi burada tekrarlanmaz.  
Faz 7: her görevde retrieval ve öğrenme geri bildirimi.  
Faz 17: öğrenme faydasının ölçümü. Öğrenme Faz 17’de başlamaz.

## Yedi kategori

| Kategori | İçerik | Taşınabilir |
| --- | --- | --- |
| `user` | Tercihler, çalışma biçimi | evet |
| `machine` | Donanım, OS, kurulu araçlar | hayır |
| `experience` | Başarı, başarısızlık, hata, çözüm, çıkarım | evet |
| `task` | Hedef, plan, durum, sonuç, kanıt | evet |
| `tool` | Yetenek, kullanım, sorun, performans | evet |
| `skill` | Prosedür, koşul, doğrulama, sürüm | evet |
| `project` | Hedef, mimari karar, bağlam | evet |

User ve machine kayıtları birbirine yazılmaz.

## Motor işlemleri

HEAD motorunda bulunanlar: `create_memory`, `get_memory`, `update_memory`, `archive_memory`, `restore_memory`, `delete_memory`, `search_memory`, `list_memories`, `get_memory_history`, `rollback_memory`, `export_memories`, `import_memories`, `record_experience_failure`, `record_experience_success`, `transition_skill`.

Motor API’sinin bulunması, Qwen’in üretim görevlerinde bu işlemleri kullanabildiği anlamına gelmez.

Kalıcı fiziksel silme yoktur. Git bellek sürümlemesi Faz 13 kapsamındadır ve `not_started`dır. SQLite sürüm geçmişi motorda vardır.

## Üretim model erişimi — HEAD

`install_memory_search` yalnızca `memory.search` kaydeder. Araç `observe` ister ve varsayılan açıktır.

Katalogda olmayanlar: `memory.create`, `memory.get`, `memory.update`, `memory.history`.

Bu yüzden P5-01 ve P5-04 FAIL’dir. Seed Python Memory Engine ile yapıldı; bu Qwen yazma başarısı değildir.

`memory.search` ve otomatik enjeksiyon özet döndürür. Tam içerik her zaman modele gitmez. P5-02 bu yüzden zayıf PASS’tir.

Hedef: Qwen üretim görevlerinde search, create, get, update, history kullanır. Canlı kanıt olmadan bu hedef `implemented` sayılmaz.

## Deneyim kaydı

HEAD `run_task` sonunda, araç çalışmış terminal görevlerde deneyim yazar.

- Başarı: `Completed && verified_success`.
- Doğrulanmamış `Completed`: failure / unverified.
- `Failed`: failure.
- Motor `record_experience_success` kendi başına `verified_success` kontrol etmez. Üretim kapısı Agent Loop’tadır.

Hedef sözleşme:

- Başarısız görev doğrulanmış gerçek olmaz; doğrulama bekleyen deneyim adayı olur.
- Başarı deneyimi model iddiasına göre değil bağımsız verification sonucuna göre yazılır.
- Verification kimliği ve kuralı deneyim kaydına bağlanır.
- Deneyim otomatik skill olmaz.

HEAD failure kaydı `category: experience`, `status: active`, `confidence: 0.6`, `verified_skill: false` yazar. Aday durum şemada yoktur. Aktif arama bu kaydı gerçek gibi sunabilir. Bu açık `MEM-004` ile kapatılır.

## Retrieval

HEAD: her turda hedef token’larıyla en fazla 4 aktif hit enjekte edilir. Kategori ve skill lifecycle süzülmez. Qwen `memory.search` çağırabilir.

Hedef: her yeni görevde experience, lesson ve uygun skill getirilir. Getirme ayrı süreçte kanıtlanır.

## Skill yaşam döngüsü

`candidate` → `testing` → `verified` → `active` → `deprecated`.

Testsiz skill `active` olamaz. HEAD Agent Loop `transition_skill` çağırmaz. Kod üretip çalıştıran skill sistemi `not_started`dır; Faz 14’tedir.

Arama HEAD’de `status: active` kullanır. Lifecycle `candidate` olsa da kayıt enjekte edilebilir. Hedef retrieval lifecycle süzer.

## Öğrenme kanıtı

1. İlk görevde başlangıç davranışı ölçülür.
2. Deneyim kaydedilir.
3. Yeni görev ayrı süreçte başlar.
4. Önceki kaydın hafızadan alındığı gösterilir.
5. Davranış farkı ölçülür.
6. Başarı bağımsız doğrulanır.

Model cümlesi kanıt değildir. Öğrenme kaynak kodu değiştirmez.

## Güvenlik

Parametreli SQL, path doğrulama, JSON boyut sınırı, sır kalıbı reddi durur. Öğrenme Policy Engine’i değiştiremez. Model `verified_success` yazamaz.

## HEAD durum özeti

| Alan | Değer |
| --- | --- |
| Motor `code_status` | implemented |
| Üretim model CRUD `code_status` | partial |
| `unit_test_status` | passed |
| `integration_test_status` | passed |
| `live_qwen_status` | failed |
| `independent_evidence_status` | recorded |
| `acceptance_status` | not_accepted |

P5-02, P5-03, P5-05, P5-06 tarihsel PASS’tir; kapanış değildir. P5-01 ve P5-04 FAIL’dir.
