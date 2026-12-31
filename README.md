# MARATON

MARATON, kullanıcının bilgisayarında çalışan, tek karar merkezine sahip yerel bir dijital ajan projesidir.

Bu depo sıfırdan oluşturulmaktadır. Önceki projelerden kod, mimari veya veri taşınmaz.

## Amaç

Kullanıcının hedefini anlamak, plan oluşturmak, kayıtlı araçları seçmek, her araç çağrısını güvenlik politikasından geçirmek, sonucu bağımsız doğrulamak ve deneyimlerden öğrenmek.

Tek karar merkezi **MARATON Core**'dur. Model planlamaya yardım eder. Güvenlik politikasını geçersiz kılamaz. Harici ajanlar, ileride kullanılırsa, yalnızca kendilerine verilen sınırlı işi yapar.

## Bu fazın durumu

Bu depo **Faz 5 kalıcı bellek motorunu** ve **Rust çekirdek geçişinin ilk uygulamasını** içerir.

Varsayılan çalışma zamanı hâlâ Python'dur. Rust workspace `rust/` altındadır.

| Özellik | Durum |
| --- | --- |
| Dizin ve paket iskeleti | implemented |
| Yapılandırma dosyaları | implemented |
| Mimari dokümanlar | implemented |
| Policy Engine | verified |
| Tool Registry | verified |
| Schema Validator | verified |
| Onay doğrulama | verified |
| Tool Gateway karar kapısı | verified |
| Model araç keşfi | verified |
| Kalıcı bellek motoru | verified |
| Rust Policy Engine | implemented |
| Rust Tool Registry ve Gateway | implemented |
| Rust Memory Engine | implemented |
| Rust varsayılan runtime | not_implemented |
| Gerçek araç yürütme | not_implemented |
| Çalışan karar döngüsü | not_implemented |
| Model bağlantısı | not_implemented |
| Bağımsız doğrulama motoru | not_implemented |
| Yerel API sunucusu | not_implemented |
| Host kontrolü | not_implemented |
| Harici ajanlar | not_implemented |

Gateway çağrıları karar üretir. Hiçbir çağrıda araç fonksiyonu çalışmaz.

Bellek motoru SQLite ve FTS5 kullanır. Rutin hafıza işlemleri onay istemez.

## Varsayılan güvenlik duruşu

- API adresi: `127.0.0.1:8741` (sunucu henüz yok)
- Model uç noktası: `http://127.0.0.1:8080/v1` (bağlantı henüz yok)
- Host kontrolü: kapalı
- Harici ajanlar: kapalı
- Sistem değişikliği, dış etki ve yıkıcı işlemler: onay gerekir
- Bilinmeyen araçlar: reddedilir

Localhost tek başına güvenlik sınırı kabul edilmez.

## Dizinler

- `config/` yapılandırma
- `docs/` mimari sözleşme
- `src/maraton/` Python paketi (referans çalışma zamanı)
- `rust/` Rust workspace (geçiş uygulaması)
- `data/` bellek, görev, denetim, kanıt ve beceri verisi
- `var/` günlük ve tarayıcı profili
- `tests/` birim, bütünleşme ve güvenlik testleri

## Çalıştırma

Bu fazda çalıştırılacak bir ajan yoktur. `python -m maraton` bir sunucu, model veya araç başlatmaz.

Testler:

```bash
python3 -m pytest tests/unit tests/security
cd rust && cargo test --workspace
```

## Belgeler

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/SECURITY.md](docs/SECURITY.md)
- [docs/MEMORY_DESIGN.md](docs/MEMORY_DESIGN.md)
- [docs/TOOL_SYSTEM.md](docs/TOOL_SYSTEM.md)
- [docs/VERIFICATION.md](docs/VERIFICATION.md)
