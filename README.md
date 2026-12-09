# Plugins OpenIDEA

Plugins pour [OpenIDEA](https://github.com/l0ng-ai/openidea) (API 1.22, OpenIDEA 0.1.59 et plus), écrits en Rust et compilés en WebAssembly.

| | Plugin | Identifiant | Rôle |
| --- | --- | --- | --- |
| <img src="plugins/mapstruct/icons/mapstruct.svg" width="32"> | [MapStruct](plugins/mapstruct/README.md) | `acoradd.mapstruct` | Complétion et navigation dans `@Mapping`, propriétés cible non mappées, quick fix |
| <img src="plugins/jpql/icons/jpql.svg" width="32"> | [JPQL](plugins/jpql/README.md) | `acoradd.jpql` | Complétion, navigation et vérifications dans les `@Query` de Spring Data JPA et les `@NamedQuery` |

## Organisation

```
├── Cargo.toml              workspace Cargo
├── sdk/openidea-plugin/    SDK des plugins, copié depuis OpenIDEA (tag v0.1.59)
├── crates/java-parser/     parseur Java tolérant, partagé par les plugins
├── plugins/<nom>/          un plugin : plugin.toml, src/, icons/, README.md
├── build.ps1 / build.sh    compilation et création des paquets .oiplugin
└── .github/workflows/      tests, lint et paquets à chaque push, release à chaque tag
```

## Compiler

Sous Windows, avec Docker (aucune installation de Rust nécessaire) :

```powershell
.\build.ps1 -Docker              # tous les plugins
.\build.ps1 -Docker mapstruct    # un seul
```

Avec Rust installé (`rustup`), sans `-Docker`. Sous Linux ou WSL : `./build.sh [plugin…]`.

Les paquets sont créés dans `dist/` : `dist/<id>-<version>.oiplugin`.

Si PowerShell refuse le script parce qu'il n'est pas signé (dépôt téléchargé en zip), lancer d'abord `Get-ChildItem -Recurse | Unblock-File`.

## Installer

*Paramètres → Plugins → ⚙ → Install Plugin from Package File…*, puis choisir le `.oiplugin`. Les paquets des releases GitHub sont signés. Ceux construits en local ne le sont pas : OpenIDEA affiche alors un avertissement à l'installation.

## Tests

```sh
cargo test --workspace
```

Des tests sur un vrai code source sont aussi disponibles (ignorés par défaut) :

```sh
JAVA_SMOKE_DIR=/chemin/projet cargo test --release -p java-parser smoke -- --ignored --nocapture
EXAMPLES_DIR=/chemin/projet cargo test --release -p openidea-plugin-acoradd-mapstruct examples -- --ignored --nocapture
EXAMPLES_DIR=/chemin/projet cargo test --release -p openidea-plugin-acoradd-jpql examples -- --ignored --nocapture
```

Les deux derniers affichent les diagnostics que le plugin produirait sur chaque fichier du projet : pratique pour repérer les faux positifs.

## Signature des paquets

Les paquets des releases sont signés par la CI GitHub avec la clé de l'éditeur `acoradd`.

Clé publique de l'éditeur `acoradd` : `15DRbdyAgtgiMAmNEotucKevmsaKs4sDZhXmABlp3T8=` Les builds locaux et ceux des pull requests ne sont pas signés.

Mise en place, une seule fois :

1. Récupérer l'outil `openidea-plugin` (Linux, par exemple dans WSL) et créer la clé :
   ```sh
   curl -fsSL https://github.com/l0ng-ai/openidea/releases/download/v0.1.59/openidea-plugin-linux-x86_64.gz | gunzip > openidea-plugin
   chmod +x openidea-plugin
   ./openidea-plugin keygen acoradd.key
   ```
   La commande affiche la **clé publique** : c'est elle qu'on enregistre avec l'éditeur `acoradd` dans le registre ou dans une marketplace.
2. Sur GitHub : *Settings → Secrets and variables → Actions → New repository secret*, nom `OPENIDEA_SIGNING_KEY`, valeur : le contenu du fichier `acoradd.key`.
3. Ranger `acoradd.key` en lieu sûr, hors du dépôt (un gestionnaire de mots de passe). Sans elle, impossible de publier une mise à jour que les installations existantes acceptent sans confirmation.

Pour signer en local : `SIGNING_KEY=acoradd.key OPENIDEA_PLUGIN=./openidea-plugin ./build.sh`.

## Publier une version

1. Créer et pousser un tag `<nom>-v<version>`, par exemple :
   ```sh
   git tag mapstruct-v0.1.2
   git push origin mapstruct-v0.1.2
   ```
2. La CI GitHub prend la version dans le tag et l'écrit dans le `plugin.toml` du paquet, puis compile le plugin, le signe, le vérifie avec `openidea-plugin check` et attache le `.oiplugin` à une release GitHub.

La `version` des `plugin.toml` du dépôt ne sert qu'aux builds locaux : inutile de la modifier pour publier.

## Ajouter un plugin

1. Créer `plugins/<nom>/` avec un `Cargo.toml` (`name = "openidea-plugin-acoradd-<nom>"`, dépendances `openidea-plugin.workspace = true` et, si besoin, `java-parser.workspace = true`), un `plugin.toml` et `src/lib.rs`.
2. Le workspace le prend automatiquement (`plugins/*`), et les scripts de build aussi.

## Mettre à jour le SDK

Remplacer `sdk/openidea-plugin/` par le dossier `sdk/rust/openidea-plugin` du tag OpenIDEA visé, retirer la section `[workspace]` et les `[dev-dependencies]` de son `Cargo.toml`, puis adapter `engines.openidea` dans chaque `plugin.toml`. Ne pas reformater ces fichiers : la CI ne vérifie le formatage que de nos crates, pour que le SDK reste identique à celui d'OpenIDEA.

## Licence

Apache 2.0. Le SDK dans `sdk/` vient du projet OpenIDEA, sous la même licence.
