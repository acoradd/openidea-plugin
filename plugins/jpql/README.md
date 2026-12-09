# <img src="icons/jpql.svg" width="28" align="top"> JPQL Support pour OpenIDEA

Plugin OpenIDEA (API 1.22, OpenIDEA 0.1.59 et plus) pour le JPQL / HQL des `@Query` de Spring Data JPA et des `@NamedQuery` de JPA. OpenIDEA colore déjà ces requêtes : ce plugin ajoute ce qui demande de connaître les entités.

## Fonctions

- **Complétion**
  - des noms d'entités après `FROM`, `JOIN`, `UPDATE` et `,`
  - des attributs après `alias.`, chemins compris (`c.client.adresse.ville`), à travers les relations, les collections (`join c.avenants a`), les `@Embedded` et les `@MappedSuperclass`
  - des paramètres après `:` (les `@Param` de la méthode, ou les noms des paramètres)
  - des alias déclarés dans la requête
- **Go to Definition** (Ctrl+clic) : un nom d'entité ouvre sa classe, un attribut son champ, un `:paramètre` le paramètre de la méthode, un alias sa déclaration dans la requête.
- **Erreurs** : entité inconnue, attribut inconnu, `:paramètre` absent de la méthode. **Avertissement** : `@Param` déclaré mais pas utilisé (Spring refuse de démarrer dans ce cas).

Les requêtes en plusieurs morceaux (`"…" + "…"`) et les text blocks (`"""…"""`) sont gérés. `@Entity(name = "…")` est respecté.

## Limites

- Les requêtes natives (`nativeQuery = true`) ne sont pas analysées.
- Seules les classes du projet sont lues. Si une entité hérite d'une classe d'un JAR (par exemple `AbstractPersistable`), ses attributs hérités ne sont pas proposés, et aucune erreur « attribut inconnu » n'est signalée sur elle.
- Les attributs sans alias (`where statut = 'A'`) et les expressions SpEL (`:#{…}`) ne sont pas vérifiés.
- La liste des entités est construite en arrière-plan à l'ouverture du projet, puis 3 secondes après chaque modification de fichiers Java. Avant la première construction, la complétion des attributs fonctionne déjà, mais pas celle des noms d'entités ni l'erreur « entité inconnue ».

## Compiler

Depuis la racine du dépôt : voir le [README principal](../../README.md#compiler).

## Installer

*Paramètres → Plugins → ⚙ → Install Plugin from Package File…*. Le plugin demande les permissions `project.read` (lire les fichiers du projet) et `events` (savoir quand des fichiers Java changent, pour mettre à jour la liste des entités).

## Tests

```sh
cargo test -p openidea-plugin-acoradd-jpql
```
