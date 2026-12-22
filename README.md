# Folio

Explorateur de fichiers pour Windows 10 et 11, fluide et inspiré de macOS. Écrit en Rust, en un seul fichier `.exe`.

![Aperçu de Folio](dist/apercu.png)

## Télécharger

[Télécharger Folio.exe](https://github.com/julot14discord-bit/folio/raw/main/dist/Folio.exe)

L'exécutable n'est pas signé : si Windows affiche un avertissement, choisir **Informations complémentaires**, puis **Exécuter quand même**.

Au premier lancement, **Remplacer** ouvre les dossiers, les disques et `Win + E` dans Folio. Ce choix ne demande pas de droits administrateur et s'annule depuis le menu **•••** ou en désinstallant Folio.

## Spotlight

`Ctrl + K` ouvre une barre de recherche au milieu de l'écran, dans tout Windows, tant que Folio est lancé (il reste en veille quand il remplace l'Explorateur). Elle trouve les applications, les fichiers et les dossiers. `Entrée` ouvre le résultat choisi, `Ctrl + Entrée` cherche directement sur Brave. Le menu **•••** permet de réserver le raccourci à Folio.

## Mises à jour

Folio lit `dist/version.txt` sur ce dépôt après son démarrage, puis toutes les trois heures. Si une version plus récente existe, un bouton **Mettre à jour** apparaît en bas de la barre latérale. Le dépôt doit être public pour que cette vérification fonctionne.

Pour publier une version : changer le numéro dans `Cargo.toml` et `assets/folio.rc`, lancer `./publier.sh`, puis pousser sur `main`.

## Raccourcis

| Touche | Action |
| --- | --- |
| `Espace` | Aperçu rapide |
| `Entrée` / `F2` | Ouvrir / renommer |
| `Ctrl + 1` à `Ctrl + 4` | Icônes, liste, colonnes, galerie |
| `Ctrl + T` / `Ctrl + W` | Nouvel onglet / fermer l'onglet |
| `Ctrl + K` | Spotlight, depuis n'importe quelle application |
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
