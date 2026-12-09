# <img src="icons/mapstruct.svg" width="28" align="top"> MapStruct Support pour OpenIDEA

Plugin OpenIDEA (API 1.21, OpenIDEA 0.1.58 et plus) qui apporte le support de MapStruct dans les mappers Java.

## Fonctions

- **Complétion** dans `@Mapping(target = "…")` et `@Mapping(source = "…")`, chemins imbriqués compris (`source = "owner.address.city"`). Côté `target`, les propriétés déjà mappées sont proposées en dernier. Côté `source`, les noms des paramètres sont aussi proposés.
- **Go to Definition** (Ctrl+B / Ctrl+clic) sur un nom de propriété : le setter pour une cible, le getter pour une source, sinon le champ, le composant de record ou le paramètre du constructeur.
- **Avertissement sur les propriétés cible non mappées** sur le nom de la méthode, comme le processeur MapStruct. `unmappedTargetPolicy` est respecté (sur `@Mapper` ou sur la `@MapperConfig` référencée par `config`) : `IGNORE` coupe l'avertissement, `ERROR` le passe en erreur.
- **Quick fix** (Alt+Entrée sur la méthode) : ajoute un `@Mapping(target = "…", ignore = true)` par propriété non mappée, et l'import si besoin.
- **Erreur sur les propriétés inconnues** dans `target` et `source`.

Les propriétés sont lues comme MapStruct les voit : getters et setters, champs publics, records, constructeurs (types immuables), héritage, et Lombok (`@Data`, `@Value`, `@Getter`, `@Setter`, `@Builder`, `@SuperBuilder`, `@AllArgsConstructor`).

## Limites

- Seules les classes **du projet** sont analysées. Un type venant d'une dépendance (JAR) n'est pas résolu : pas de complétion pour lui, et pas d'avertissement sur une méthode qui l'utilise (pour éviter les faux positifs).
- Pas d'avertissement sur les méthodes avec `@InheritConfiguration`, `@InheritInverseConfiguration`, `@BeanMapping(ignoreByDefault = true)`, `target = "."`, ou une source `Map`/collection.
- Les types génériques des mappers de base (`BaseMapper<E, D>`) ne sont pas résolus.

## Compiler

Depuis la racine du dépôt : voir le [README principal](../../README.md#compiler).

## Installer

*Paramètres → Plugins → ⚙ → Install Plugin from Package File…*, puis choisir le `.oiplugin`. Le plugin demande seulement la permission `project.read` (lire les fichiers du projet).

## Tests

```sh
cargo test -p openidea-plugin-acoradd-mapstruct
```
