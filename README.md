# PrintLocal

**[PrintLocal 0.7 · Appairage, 15 formats et parité portable](docs/version-07.md)** · Ouvrir `dist/PrintLocal.app` sur ce Mac (Apple silicon et Intel), ou les paquets 0.7 Windows et Linux dans `dist/`. [PrintLocal Lite](docs/lite.md) : ligne de commande de 0,5 Mo pour machines modestes, 32 bits et ARMv7. [Cahier de qualification matériel](docs/qualification-materiel.md).

Projet d’application de bureau libre et légère pour connecter, configurer, administrer et utiliser des imprimantes sans logiciel constructeur obligatoire. Cibles macOS, Windows et Linux. Fonctionnement local, sans compte, télémétrie ni cloud imposé. Première référence HP DeskJet 2630.

**Licence** — Distribué sous [licence MIT](LICENSE) (composants embarqués sous licences MIT et ISC, notices dans `dist/`). **Historique · Mission 00** — Étude et prototype en lecture seule, étape initiale sans interface graphique.

## Reproduire

Depuis la racine, Python 3.10+ prévu, bibliothèque standard uniquement. Tests isolés sans réseau ni imprimante.

```sh
python3 -B -m unittest discover -s tests -v
```

Pour une mesure réelle, vérifier manuellement que le Mac est connecté au Wi-Fi Direct de la HP et que 192.168.223.1 lui appartient. Ne pas exécuter sur un autre réseau. Aucun mot de passe à transmettre. Pas de câble requis pour ces sondes.

```sh
python3 -B tools/diagnostic.py
```

Le nom du rapport UTC apparaît dans le terminal. Lire le JSON dans `reports/` (local, mode 0600, ignoré par Git). Seuls des indicateurs, codes HTTP et valeurs filtrées sont conservés. Relire le modèle et la version avant tout partage. Un résultat inconnu ne conclut rien sur la compatibilité.

- [Mesures, limites et matrice HP](docs/compatibilite.md) · [Compatibilité multi-marques](docs/compatibilite-generale.md)
- [Sources et licences](docs/sources.md)
- [Architecture et risques](docs/architecture.md)
- [Jalons](ROADMAP.md) · [Règles](AGENTS.md)

## Wi-Fi Direct sans Internet sur ce Mac

Ouvrir Diagnostic-HP.command dans le Finder avant de quitter le réseau habituel. Le lanceur attend la confirmation au clavier. Passer manuellement sur le Wi-Fi Direct de la HP, puis appuyer sur Entrée dans Terminal. Attendre la confirmation d’enregistrement avant de rétablir Internet. Le rapport reste dans reports/ même après la déconnexion. Le lanceur utilise Python Homebrew dans /opt/homebrew/bin.

## Mission 01

[Architecture, mesures et reproduction](docs/mission-01.md). Les prototypes de comparaison se trouvent dans `experiments/`.

Le [bilan matériel de la mission 01](docs/mission-01.md#essai-matériel-du-17-décembre-2026-à-03-h-29-utc) précise la procédure de comparaison des trois lecteurs sur la HP du réseau local. Le lanceur Wi-Fi Direct reste indépendant.
