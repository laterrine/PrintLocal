# PrintLocal

**PrintLocal 0.7 · Appairage, 15 formats et parité portable** · Ouvrir `dist/PrintLocal.app` sur ce Mac (Apple silicon et Intel), ou les paquets 0.7 Windows et Linux dans `dist/`. PrintLocal Lite : ligne de commande de 0,5 Mo pour machines modestes, 32 bits et ARMv7.

Projet d’application de bureau libre et légère pour connecter, configurer, administrer et utiliser des imprimantes sans logiciel constructeur obligatoire. Cibles macOS, Windows et Linux. Fonctionnement local, sans compte, télémétrie ni cloud imposé. Première référence HP DeskJet 2630.

**Licence** — Distribué sous [licence MIT](LICENSE) (composants embarqués sous licences MIT et ISC, notices dans `dist/`). **Historique · Mission 00** — Étude et prototype en lecture seule, étape initiale sans interface graphique.

## Reproduire

Depuis la racine, Python 3.10+ prévu, bibliothèque standard uniquement.

Pour une mesure réelle, vérifier manuellement que le Mac est connecté au Wi-Fi Direct de la HP et que 192.168.223.1 lui appartient. Ne pas exécuter sur un autre réseau. Aucun mot de passe à transmettre. Pas de câble requis pour ces sondes.

```sh
python3 -B tools/diagnostic.py
```

Le nom du rapport UTC apparaît dans le terminal. Lire le JSON dans `reports/` (local, mode 0600, ignoré par Git). Seuls des indicateurs, codes HTTP et valeurs filtrées sont conservés. Relire le modèle et la version avant tout partage. Un résultat inconnu ne conclut rien sur la compatibilité.

## Wi-Fi Direct sans Internet sur ce Mac

Ouvrir Diagnostic-HP.command dans le Finder avant de quitter le réseau habituel. Le lanceur attend la confirmation au clavier. Passer manuellement sur le Wi-Fi Direct de la HP, puis appuyer sur Entrée dans Terminal. Attendre la confirmation d’enregistrement avant de rétablir Internet. Le rapport reste dans reports/ même après la déconnexion. Le lanceur utilise Python Homebrew dans /opt/homebrew/bin.

## Inspirations

Projets étudiés en lecture seule pour comprendre les protocoles d’imprimantes. Aucun code de ces projets n’est repris dans PrintLocal : l’implémentation est indépendante.

- [Inkvolt](https://github.com/gabandres/inkvolt) (MIT, sauf le module `pdf/` en AGPL-3.0) : client IPP, eSCL, LEDM, CDM et SNMP. Référence pour les protocoles à parler et pour la séparation entre le moteur et les adaptateurs propres à chaque système.
- [NAPS2](https://github.com/cyanfish/naps2) (GPL-2.0 ou ultérieure, `NAPS2.Escl` en LGPL-2.1 ou ultérieure) : référence pour la découverte réseau et les capacités des scanners en eSCL.
- [hp-printer-wifi-setup](https://github.com/embeddedt/hp-printer-wifi-setup) (licence non identifiée) : étude de la configuration Wi-Fi des HP par LEDM.
- [node-hp-scan-to](https://github.com/manuc66/node-hp-scan-to) (MIT) : piste pour le choix du protocole de numérisation HP et le repli eSCL.
- [Gist de ybart](https://gist.github.com/ybart/8be271ae6b61997fefbd03a1f4221573) (licence non explicite) : consulté, non retenu.
