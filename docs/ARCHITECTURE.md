# MARATON Mimarisi

Durum sözlüğü: `planned`, `not_implemented`, `implemented`, `verified`.

Bu belge Faz 3 sözleşmesidir. Aşağıdaki motorlar çalışır durumda değildir.

## Tek karar merkezi

| Kural | Durum |
| --- | --- |
| Kullanıcı girdisini MARATON Core karşılar | planned |
| Planlama ve karar Core tarafından yönetilir | planned |
| Araç seçimi Core tarafından yapılır | planned |
| Model karar sürecine yardım eder | planned |
| Model güvenlik politikasını geçersiz kılamaz | planned |
| Araçlar yeni ajan veya kontrol döngüsü başlatamaz | planned |
| Harici ajan yalnızca sınırlı iş yapar | planned |

MARATON Core tek planlayıcıdır. Agent Zero, Letta, Hermes veya başka bir ajan Core'un yerine geçemez.

Harici ajan kullanılırsa:

1. Görev kapsamını MARATON belirler.
2. Yetkileri MARATON belirler.
3. Çıktıyı MARATON değerlendirir.
4. Sonucu Verification doğrular.
5. Alt ajan merkezi politikayı atlayamaz.

Harici ajanlar bu fazda kapalıdır. Durum: `not_implemented`. Yapılandırmada `external_agents = "disabled"`.

## Modüller

Tüm modüller aynı Python paketindedir. Bu, tek makinede çalışan sistemi gereksiz mikroservislere bölmemek içindir.

| Modül | Görev | Durum |
| --- | --- | --- |
| `maraton.core` | Karar döngüsü, plan, araç seçimi | not_implemented |
| `maraton.policy` | Risk, izin, onay | not_implemented |
| `maraton.tools` | Merkezi Tool Registry | not_implemented |
| `maraton.adapters` | Dosya, terminal, host, tarayıcı bağdaştırıcıları | not_implemented |
| `maraton.memory` | Yedi bellek kategorisi | not_implemented |
| `maraton.model` | OpenAI uyumlu model istemcisi | not_implemented |
| `maraton.verify` | Bağımsız doğrulama | not_implemented |
| `maraton.learn` | Deneyim ve beceri kapısı | not_implemented |
| `maraton.api` | Yerel API ve kullanıcı yüzeyi | not_implemented |

Paket dizinleri ve `__init__.py` dosyaları bu fazda oluşturulmuştur. Durum: `implemented` (yalnızca iskelet).

## Süreç sınırları

| Süreç | Ne zaman | Durum |
| --- | --- | --- |
| MARATON ana süreci | Uygulama çalışınca | not_implemented |
| Model sunucusu | Model gerektiğinde, tek örnek | not_implemented |
| Tarayıcı | Tarayıcı görevinde, ayrı profil | not_implemented |
| Harici ajan konteyneri | Açıkça izin verilirse | not_implemented |

Aynı anda birden fazla büyük model yüklenmez. Gereksiz süreçler sürekli açık tutulmaz.

Model sağlayıcısı Core'a gömülü değildir. Core, OpenAI uyumlu istemci sözleşmesine bağlanır. Varsayılan uç nokta `http://127.0.0.1:8080/v1` olarak yapılandırılmıştır. Bağlantı kurulmamıştır.

## Veri akışı

Planlanan akış:

1. Kullanıcı isteği API veya CLI üzerinden Core'a gelir.
2. Core bellekten ilgili özeti okur.
3. Core plan ve beklenen sonucu yazar.
4. Model yardımcı yanıt veya araç çağrısı üretir.
5. Araç çağrısı şema, kayıt ve politika kontrolünden geçer.
6. Onay gerekiyorsa kullanıcı onayı beklenir.
7. Araç çalışır.
8. Verification kanıt toplar.
9. Core sonucu kullanıcıya ancak doğrulama kaydıyla bildirir.
10. Görev ve deneyim belleğe yazılır.

Bu akışın hiçbiri bu fazda yürütülmez. Durum: `planned`.

## Karar döngüsü

Planlanan döngü adım tavanına sahiptir. Modelin "tamamlandı" demesi görevi kapatmaz. Zaman aşımına uğrayan araç kendiliğinden yeniden çalıştırılmaz. Belirsiz sonuçta önce mevcut durum doğrulanır.

Durum: `planned`.

## Host ve dış sistem

Host kontrolü varsayılan kapalıdır. Yapılandırma: `host_control = "disabled"`.

Host ekranı, fare, klavye, gerçek masaüstü pencereleri ve izole konteyner masaüstü ayrı katmanlardır. Bu katmanlar bu fazda yoktur. Durum: `not_implemented`.
