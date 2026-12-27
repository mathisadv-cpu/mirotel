# MiroTel

Affichez l'écran de votre téléphone Android sur votre PC Windows, par le Wi-Fi.

**[Télécharger la dernière version](https://github.com/mathisadv-cpu/mirotel/releases/latest)** : le fichier `-Setup.exe` pour le PC, le fichier `.apk` pour le téléphone.

<p><img src="docs/pc.png" alt="Fenêtre de MiroTel sur le PC, avec le code et les réglages" width="560"> <img src="docs/telephone.png" alt="MiroTel sur le téléphone, avec la liste des PC et le champ du code" width="200"></p>

Il faut Windows 10 ou 11 (64 bits) et Android 8 ou plus récent. MiroTel transmet l'image, pas le son, et ne permet pas de commander le téléphone depuis le PC.

## Installation

**Sur le PC** : lancez `MiroTel-x.y.z-Setup.exe`. Windows peut afficher « Windows a protégé votre ordinateur », car l'installateur n'a pas de certificat payant : cliquez sur *Informations complémentaires*, puis *Exécuter quand même*. L'installateur demande les droits d'administrateur pour autoriser MiroTel dans le pare-feu, uniquement depuis votre réseau local.

**Sur le téléphone** : ouvrez le fichier `.apk` et autorisez l'installation quand Android le demande.

## Utilisation

1. Connectez le téléphone et le PC au même réseau.
2. Ouvrez MiroTel sur les deux.
3. Sur le téléphone, choisissez le PC, saisissez le code à 6 chiffres affiché sur le PC et touchez *Se connecter*.
4. Acceptez le partage de l'écran. Android redemande cet accord à chaque projection.

Pendant la projection : `F11` ou double-clic pour le plein écran, `Échap` pour en sortir.

## Réglages

Ils se trouvent sur le PC et s'appliquent aussitôt, même pendant la projection.

| Réglage | Choix | Conseil |
|---|---|---|
| Profils | Wi-Fi faible, Fluide, Équilibré, Qualité | Le plus simple pour commencer |
| Résolution | 480p à 2160p, ou native | 720p si l'image saccade |
| Images par seconde | 15 à 144 | Au-delà de 60, l'écran du téléphone doit être assez rapide |
| Débit maximal | 0,5 à 80 Mbit/s | 6 à 12 en Wi-Fi 5 GHz, 2 à 4 en Wi-Fi faible |
| Baisser le débit si le Wi-Fi ralentit | oui / non | À laisser activé |
| Image complète toutes les | 1 à 30 s | Une valeur basse consomme plus de débit |

La fenêtre peut aussi rester au premier plan, pivoter et afficher les mesures en direct. Si le téléphone ne sait pas encoder la résolution demandée, MiroTel prend la plus proche qui fonctionne.

## Mises à jour

Chaque nouvelle version est publiée dans les [Releases](https://github.com/mathisadv-cpu/mirotel/releases). L'option **mises à jour automatiques** est activée au départ et se désactive séparément sur le PC et sur le téléphone.

| | PC | Téléphone |
|---|---|---|
| Recherche | À l'ouverture, puis toutes les 6 heures | À l'ouverture |
| Téléchargement | Automatique | Automatique |
| Installation | À la fermeture de MiroTel, ou tout de suite avec *Installer et redémarrer* | Dès que le fichier est prêt, jamais pendant une projection |
| Confirmation | Windows demande l'accord de l'administrateur | Android demande la première fois d'autoriser MiroTel à installer des applications, et peut demander de confirmer |

Option désactivée, rien n'est cherché tout seul : utilisez *Rechercher une mise à jour*. Avant l'installation, MiroTel compare l'empreinte SHA-256 du fichier à celle donnée par GitHub. Android vérifie en plus que la nouvelle version est signée avec la même clé.

Gardez la même version sur les deux appareils : si elles sont incompatibles, MiroTel le signale.

## En cas de problème

- **Le PC n'apparaît pas** : saisissez l'adresse affichée en bas de la fenêtre du PC. Certains réseaux d'invités ou d'entreprise empêchent les appareils de se voir ; le partage de connexion du téléphone est alors une solution.
- **L'image saccade** : choisissez *Fluide* ou *Wi-Fi faible*, et préférez un Wi-Fi 5 GHz ou un PC branché en Ethernet.
- **L'image est noire dans certaines applications** : les applications bancaires et de vidéo protégée interdisent la capture. MiroTel ne peut pas le contourner.
- **Windows ne peut pas décoder la vidéo** : sur une édition « N » de Windows, installez le *Media Feature Pack*.

## Sécurité

Le flux va directement du téléphone au PC, sans serveur. Il est chiffré (ChaCha20-Poly1305) avec une clé tirée du code par SPAKE2 : écouter le réseau ne permet pas de retrouver le code. Après 5 mauvais codes, le PC en crée un nouveau.

## Pour les développeurs

- `crates/core` : protocole, chiffrement, découverte, contrôle du débit (Rust)
- `crates/pc` : application Windows (Rust, egui, Media Foundation)
- `crates/android` : encodage et envoi (Rust, MediaCodec)
- `android` : écran et autorisations Android, qui imposent un peu de Java
- `installer` : installateur (Inno Setup)

```sh
cargo test -p mirotel-core -p mirotel
cargo run --release -p mirotel
```

Pour l'APK, il faut le SDK, le NDK et Java 17 : `scripts/build-android-libs.sh`, puis `gradle -p android assembleRelease`.

### Publier une nouvelle version

1. Changez `version` dans `Cargo.toml`, puis lancez `cargo check` pour mettre à jour `Cargo.lock`.
2. Décrivez les nouveautés dans `docs/notes/x.y.z.md`.
3. Envoyez le tout avec une étiquette :

```sh
git commit -am "Version 1.0.1"
git tag v1.0.1
git push origin main v1.0.1
```

La clé de signature Android est dans les secrets du dépôt (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`). Gardez-en une copie : sans elle, les téléphones refusent les mises à jour.

GitHub compile, teste sur émulateur, puis publie l'installateur et l'APK. Les applications déjà installées les trouvent ensuite toutes seules.
