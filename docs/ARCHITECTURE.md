# MARATON Mimarisi

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bu belge Faz 5 ve Rust geçiş durumunu yansıtır. Karar döngüsü ve gerçek araç yürütmesi yoktur.

Varsayılan çalışma zamanı Python'dur. Rust çekirdeği `rust/` altında ayrı crate'ler olarak durur. Python kodu silinmedi.

## Tek karar merkezi

| Kural | Durum |
| --- | --- |
| Kullanıcı girdisini MARATON Core karşılar | not_implemented |
| Planlama ve karar Core tarafından yönetilir | not_implemented |
| Araç seçimi Core tarafından yapılır | not_implemented |
| Model karar sürecine yardım eder | not_implemented |
| Model güvenlik politikasını geçersiz kılamaz | verified |
| Araçlar yeni ajan veya kontrol döngüsü başlatamaz | verified |
| Harici ajan yalnızca sınırlı iş yapar | planned |

MARATON Core tek planlayıcı olacaktır. Agent Zero, Letta, Hermes veya başka bir ajan Core'un yerine geçemez.

Harici ajanlar kapalıdır. Durum: `not_implemented`. Yapılandırmada `external_agents = "disabled"`.

## Modüller

Python paketi referans uygulamadır. Rust crate'leri aynı sorumlulukları taşır.

| Modül | Python | Rust crate | Rust durum |
| --- | --- | --- | --- |
| Core | not_implemented | `maraton-core` | implemented (koordinasyon; karar döngüsü yok) |
| Policy | verified | `maraton-policy` | implemented |
| Tools / Gateway | verified | `maraton-tools` | implemented |
| Memory | verified | `maraton-memory` | implemented |
| Model | not_implemented | `maraton-model` | implemented (yalnızca arayüz) |
| Verification | not_implemented | `maraton-verification` | implemented (yalnızca arayüz) |
| API | not_implemented | `maraton-api` | implemented (sunucu yok) |
| Adapters | not_implemented | yok | not_implemented |
| Learn | not_implemented | bellek skill yaşam döngüsü | implemented (kod çalıştıran skill yok) |

Bağımlılık yönü: `maraton-core` → policy, tools, memory, model, verification. `maraton-tools` → policy. `maraton-api` → core. Memory bağımsızdır. Döngüsel bağımlılık yoktur.

Model katmanı araç çalıştırmaz. Gateway her çağrıda Policy Engine kararını yeniden uygular. `execution_performed` false kalır.

## Süreç sınırları

| Süreç | Ne zaman | Durum |
| --- | --- | --- |
| MARATON ana süreci | Uygulama çalışınca | not_implemented |
| Model sunucusu | Model gerektiğinde, tek örnek | not_implemented |
| Tarayıcı | Tarayıcı görevinde, ayrı profil | not_implemented |
| Harici ajan konteyneri | Açıkça izin verilirse | not_implemented |

Model bağlantısı kurulmamıştır.

## Veri akışı

Planlanan akışın bu fazdaki parçası:

1. Yapılandırılmış araç çağrısı Gateway'e gelir.
2. Registry aracı bulur.
3. Şema doğrulanır.
4. Policy Engine karar verir.
5. Gerekirse onay doğrulanır.
6. Denetim kaydı yazılır.
7. Gateway yürütme yapmadan döner.

Bellek motoru bağımsız çalışır. Core, model, Verification ve kullanıcı arayüzü bu akışa henüz bağlı değildir. Durum: `planned`.

Rutin bellek işlemleri onay istemez. Yüksek etkili araç çağrıları Policy Engine üzerinden kalır.

Gerçek araç yürütmesi Gateway'in arkasına sonra eklenecektir. Bugün Gateway hiçbir aracı çalıştırmaz. Durum: `not_implemented`.

## Karar döngüsü

Core karar döngüsü: `not_implemented`.

Gateway içindeki güvenlik sırası Python'da `verified`, Rust'ta `implemented`.

## Host ve dış sistem

Host kontrolü varsayılan kapalıdır ve Policy Engine tarafından reddedilir. Durum: `verified`.

Host bağdaştırıcıları: `not_implemented`.
