# Keykus Launcher

Kurulumsuz, Türkçe, hızlı bir Minecraft launcher (Windows 10/11). Rust + Tauri 2.

- Profiller: Vanilla, Fabric, Quilt, Forge, NeoForge
- Modrinth ve CurseForge modları / modpackleri
- Kendi Minecraft sunucunu aç (Vanilla, Paper, Purpur, Fabric, Quilt, Forge, NeoForge)
- Microsoft ya da çevrimdışı hesap, skin ve pelerin
- Resmî launcher, Prism ve CurseForge'dan içe aktarma

**İndir:** [Releases](https://github.com/sswird/keykuslauncher/releases/latest) · **Site:** https://sswird.github.io/keykuslauncher/

![Ana sayfa](docs/img/ana-sayfa.png)

## Derleme

```
cd src-tauri
cargo build --release --bin KeykusLauncher
```

CurseForge araması için derlerken `KEYKUS_CF_KEY` ortam değişkenine kendi CurseForge API anahtarını ver. Anahtar depoda tutulmaz.

Minecraft, Mojang AB'nin markasıdır; bu proje Mojang ya da Microsoft ile bağlantılı değildir.
