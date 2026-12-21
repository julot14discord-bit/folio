# Folio

Explorateur de fichiers pour Windows 10 et 11, fluide et inspiré de macOS. Écrit en Rust, en un seul fichier `.exe`.

![Aperçu de Folio](dist/apercu.png)

## Télécharger

[Télécharger Folio.exe](https://github.com/julot14discord-bit/folio/raw/main/dist/Folio.exe)

L'exécutable n'est pas signé : si Windows affiche un avertissement, choisir **Informations complémentaires**, puis **Exécuter quand même**.

Au premier lancement, **Remplacer** ouvre les dossiers, les disques et `Win + E` dans Folio. Ce choix ne demande pas de droits administrateur et s'annule depuis le menu **•••** ou en désinstallant Folio.

## Raccourcis

| Touche | Action |
| --- | --- |
| `Espace` | Aperçu rapide |
| `Entrée` / `F2` | Ouvrir / renommer |
| `Ctrl + 1` à `Ctrl + 4` | Icônes, liste, colonnes, galerie |
| `Ctrl + T` / `Ctrl + W` | Nouvel onglet / fermer l'onglet |
| `Ctrl + F` / `Ctrl + L` | Rechercher / aller à un dossier |
| `Ctrl + Maj + N` | Nouveau dossier |
| `Ctrl + Z` | Annuler |

## État des tests

Testé sous Wine, pas encore sur un vrai Windows. Non testés : la restauration depuis la corbeille, la compression zip, et les pages Applications et Récents.

## Compiler

Depuis Linux, avec Rust et mingw-w64 :

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release
```

Le résultat est dans `target/x86_64-pc-windows-gnu/release/Folio.exe`.

## Crédits

Police [Inter](https://rsms.me/inter/) (licence OFL) et icônes [Lucide](https://lucide.dev) (licence ISC). Textes des licences dans `assets/`.
