# MARATON Mimarisi

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bu belge Faz 5 durumunu yansıtır. Karar döngüsü ve gerçek araç yürütmesi yoktur.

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

Tüm modüller aynı Python paketindedir.

| Modül | Görev | Durum |
| --- | --- | --- |
| `maraton.core` | Karar döngüsü, plan, araç seçimi | not_implemented |
| `maraton.policy` | Risk, izin, onay, denetim kaydı | verified |
| `maraton.tools` | Tool Registry, şema, Gateway | verified |
| `maraton.adapters` | Dosya, terminal, host, tarayıcı bağdaştırıcıları | not_implemented |
| `maraton.memory` | Yedi bellek kategorisi, SQLite, FTS5 | verified |
| `maraton.model` | OpenAI uyumlu model istemcisi | not_implemented |
| `maraton.verify` | Bağımsız doğrulama | not_implemented |
| `maraton.learn` | Deneyim ve beceri kapısı | not_implemented |

| `maraton.api` | Yerel API ve kullanıcı yüzeyi | not_implemented |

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

Gateway içindeki güvenlik sırası: `verified`.

## Host ve dış sistem

Host kontrolü varsayılan kapalıdır ve Policy Engine tarafından reddedilir. Durum: `verified`.

Host bağdaştırıcıları: `not_implemented`.
