# Audit : ce que la version Rust fait, comparée à OBS, Streamlabs et StreamElements

État au 6 décembre 2026 (source média comprise). Référence OBS : le code de ce
dépôt (`frontend/forms/*.ui`, `frontend/dialogs`, `frontend/settings`,
`plugins/`). Chaque ligne est vérifiée dans le code de `rust/crates/obs-app`.

Statuts : **Fait** (marche comme dans OBS ou mieux), **Partiel** (visible ou
en partie seulement, la limite est dite), **Absent**. Les totaux en fin de
fichier sont comptés à partir des tableaux.

Constat d'ensemble : les fondations de libobs (réglages, collections, audio,
filtres audio, raccourcis, modules) sont portées et testées contre le C, mais
**l'application enregistre (vidéo et pistes audio) et diffuse (RTMP, RTMPS,
SRT, RIST, avec délai et reconnexion)**, tient un tampon de relecture et
alimente la caméra virtuelle d'OBS ; la modification des collections a
commencé (lot 1). Restent surtout le multipiste vidéo et une partie des
sources.

## 1. Fenêtre principale et menus

OBS a 15 menus et 102 actions (`OBSBasic.ui`). La version Rust n'a pas de
barre de menus : une barre latérale (Éditeur, Mode studio, Statistiques,
Disposition, Code source, Dossier d'OBS, Réglages).

| Fonction | Statut | Remarque |
|---|---|---|
| Menu Fichier : afficher les enregistrements, remux, paramètres, dossiers | Fait | ordre d'OBS : afficher les enregistrements (dossier du profil, grisé sans dossier), convertir des enregistrements, paramètres, dossier des paramètres, dossier du profil, fichier de la collection, quitter |
| Menu Édition : annuler / rétablir | Fait | 50 étapes, Ctrl+Z / Ctrl+Y, nom de l'action dans le menu |
| Copier / coller une source, une référence, un doublon | Fait | Ctrl+C, Ctrl+V (référence), Coller (Dupliquer) ; transformation, rognage, fusion, transitions et filtres repris comme OBS ; captures et périphériques en référence seulement |
| Copier / coller les filtres | Fait | sources et scènes, noms « Filtre 2 » en cas de doublon, ordre d'OBS |
| Transformer : éditer, copier, coller, réinitialiser | Fait | menu Édition et clic droit, Ctrl+E, Ctrl+Maj+C / V, Ctrl+R ; calculs d'OBS portés et testés |
| Rotation 90° / 180°, miroirs | Fait | le coin haut gauche reste en place, comme OBS |
| Ajuster à l'écran, étirer, centrer (H, V, les deux) | Fait | Ctrl+F, Ctrl+S, Ctrl+D ; centrer demande la taille de la source (images, couleurs, scènes, éléments avec cadre ; les captures l'auront avec le moteur vidéo) |
| Ordre : monter, descendre, tout en haut, tout en bas | Fait | menu Édition, clic droit, barre ↑ ↓ |
| Mise à l'échelle de l'aperçu (fenêtre, canevas, sortie), zoom | Fait | Barre sous l'aperçu (Réduire, pourcentage, Agrandir, liste Adapter à la fenêtre / Canevas / Sortie, « Mise à l’échelle (LxH) » en zoom manuel, barres de défilement horizontale et verticale), sous-menu « Mise à l'échelle de l'aperçu » dans Édition et au clic droit de l'aperçu ; calculs d'OBS en pixels entiers (`GetScaleAndCenterPos`, `GetCenterPosFromFixedScale`, 8^(1/32) par cran, ±32 crans, `ClampScrollingOffsets`, décalage proportionnel au zoom). Espace maintenu : molette pour zoomer, glisser pour faire défiler, comme OBS. Non enregistré entre deux sessions, comme OBS. |
| Verrouiller l'aperçu | Fait | Édition > Verrouiller la prévisualisation : ni choix ni déplacement à la souris dans l'aperçu ; rangé dans la collection (`preview_locked`) sans étape d'annulation, comme OBS |
| Menu Profil : nouveau, dupliquer, renommer, supprimer, importer, exporter | Fait | comme OBS (dossier tiré du nom, `[General] Name`, `user.ini`) ; désactivé tant qu'OBS est ouvert ; sans l'assistant de configuration (absent) |
| Menu Collection : nouvelle, dupliquer, renommer, supprimer, importer, exporter | Fait | tout comme OBS (nom de fichier sûr, nouveaux uuid, export trié, `user.ini`) ; import d'OBS Studio, OBS Classic, Streamlabs et XSplit (importateur ci-dessous) ; « Vérifier les fichiers manquants » |
| Changer de collection | Fait | menu du bloc Scènes |
| Changer de profil | Fait | menu Profil, résolution, FPS et audio du profil relus |
| Fichiers manquants | Fait | au chargement et par Collection de scènes > Vérifier les fichiers manquants : détection des greffons d'OBS (image, média local, diaporama, VLC, textes lus d'un fichier, masque, LUT, stinger), nouveau fichier par ligne (les voisins du même dossier proposés), recherche dans un dossier (trois niveaux sans trouvaille), effacement, Appliquer en une étape d'annulation ; `--disable-missing-files-check` |
| Menu Affichage : barres d'outils des listes, barre d'état, icônes des sources, barre de contexte | Fait | menu « Afficher » : barres d'outils des docks (Scènes, Sources, mixeur), barre d'outils Sources (barre de l'élément choisi), icônes de source, barre d'état, Statistiques ; cases rangées dans [BasicWindow] de user.ini (`ShowListboxToolbars`, `ShowContextToolbars`, `ShowSourceIcons`, `ShowStatusBar`), seulement si OBS est fermé |
| Plein écran de l'interface, toujours au premier plan | Fait | « Interface plein écran » (F11) et « Toujours au premier plan » (`AlwaysOnTop`, repris au démarrage) dans le menu Afficher |
| Scènes en grille ou en liste | Fait | Afficher > Mode d'affichage des scènes (Liste / Grille), rangé dans user.ini (`gridMode`) ; en grille, cases de 154 px au plus qui se partagent la largeur (`recalculateGridSize`), pastille de la scène au programme, sélection et survol en fondu, double-clic, menu contextuel, renommage sur place, glisser-déposer en deux dimensions |
| Projecteurs (aperçu, programme, source, scène, multivue) | Fait | `projector.rs` : menus d'OBS (clic droit de l'aperçu, du programme en mode studio, d'une scène, d'une source ; Afficher > Ouvrir la Vue Multiple ; zone de notification), chacun avec les écrans « nom : L×H @ x,y » puis « Nouvelle fenêtre » ; fenêtre « Projecteur - … » de 480 × 270 ou plein écran sur l'écran choisi ; clic droit Plein écran / Fenêtré / Ajuster la fenêtre au contenu / Toujours au premier plan / Fermer, Échap ferme ; `ProjectorAlwaysOnTop`, `HideProjectorCursor`, `CloseExistingProjectors`, 10 écrans au plus ; `saved_projectors` rangé dans la collection comme OBS (géométrie `QWidget::saveGeometry` en base64) et rouvert avec `SaveProjectors`. Vérifié sur le vrai programme (fenêtres rouvertes aux positions rangées, liste réécrite à la fermeture). Le contenu suit l'aperçu : images et couleurs, cadres nommés pour les sources que le moteur vidéo rendra |
| Menu Docks : afficher / masquer, réinitialiser, verrouiller | Fait | menu Disposition, mieux : dispositions toutes prêtes, détachement en vraies fenêtres |
| Docks navigateur personnalisés | Fait | `browser_docks.rs` : Docks > « Docks Internet personnalisés... », tableau d'OBS (nom du dock, URL, corbeille, ligne vide pour en ajouter ; Appliquer ou Fermer), réglage `ExtraBrowserDocks` de user.ini écrit comme `SaveExtraBrowserDocks` (`{title, url, uuid}`) ; un dock créé s'ouvre dans sa fenêtre (460 × 600), ceux d'OBS arrivent à droite ; affichés, cachés et détachés comme les autres blocs ; script `document.referrer` des tableaux de bord Twitch. Navigateur WebView2 (moteur d'Edge) au lieu du CEF d'OBS, cookies dans `%APPDATA%\obs-rs-studio\navigateur` ; la page est cachée sous les menus et fenêtres de l'interface. Vérifié sur le vrai programme (page affichée dans le bloc) |
| Menu Outils : assistant de configuration auto | Absent | |
| Outils : sous-titres, minuteur de sortie, scripts, sélecteur de scène auto, caméra virtuelle, WebSocket | Partiel | menu Outils. Fait : Commutateur de scène automatique (`scene_switcher.rs`, dialogue d'OBS : règles fenêtre → scène, titre exact puis expression régulière sur tout le titre, « Passer à : » sinon, intervalle 50 à 20 000 ms, Démarrer / Arrêter ; rangé dans `modules` > `auto-scene-switcher` de la collection comme OBS ; scènes suivies par identifiant ; vérifié sur le vrai programme). Paramètres du serveur WebSocket (voir « WebSocket » plus bas). Caméra virtuelle : voir section 7. Reste : sous-titres, minuteur de sortie, scripts |
| Gestionnaire de plugins | Absent | |
| Menu Aide : journaux (voir, envoyer), plantages, mises à jour, à propos, nouveautés | Fait | portail d'aide, site, Discord ; Fichiers journaux (dossier, envoi du journal actuel et précédent, journal actuel) ; Rapports d'erreurs (dossier, envoi du dernier rapport) ; mises à jour (releases `rust-vX.Y.Z` du dépôt : recherche manuelle et au démarrage tous les 4 jours selon `EnableAutoUpdates`, « Me le rappeler ultérieurement », « Ignorer la version », téléchargement vérifié par SHA-256, programme remplacé et relancé), « Vérifier l'intégrité du fichier » (empreinte du programme comparée à la version publiée, retéléchargé s'il diffère), « Nouveautés » (notes de la version, montrées une fois après une mise à jour) et « Notes de version » (`updates.rs`) ; À propos |
| Mode sans échec, réparation | Partiel | réparation faite (« Vérifier l'intégrité du fichier ») ; le mode sans échec désactive plugins tiers, scripts et WebSocket ; le WebSocket existe désormais, plugins et scripts pas encore (lignes Absent plus bas) : le mode viendra avec eux |
| Barre d'état : enregistrement, diffusion, images perdues, débit, processeur | Fait | processeur, mémoire, passes, format ; enregistrement : « REC hh:mm:ss », « (en pause) », point rouge, chemin et Mo écrits au survol ; diffusion (`OBSBasicStatusBar`) : durée, icône en direct, débit « kbps » toutes les deux secondes, « Paquets perdus (réseau) : x (y%) », carré de congestion aux seuils d'OBS (moyenne sur quatre secondes, gris pendant la coupure), « Déconnecté, reconnexion dans N seconde(s) (tentative n° X) », « Tentative de reconnexion... », « Reconnexion réussie », « Retard (N s) », « Retard (commence / s'arrête dans N s) » ; vérifié sur capture pendant une vraie diffusion |
| Icône dans la zone de notification | Fait | `tray.rs` : icône et info-bulle d'OBS, clic pour afficher ou cacher, menu Restaurer / Réduire et « Quitter OBS » ; réglages d'OBS appliqués (`SysTrayEnabled`, `SysTrayWhenStarted`, `SysTrayMinimizeToTray` par les messages de la fenêtre) ; vérifié sur le vrai programme. Sous-menus des projecteurs de l'aperçu et du programme (écrans, « Nouvelle fenêtre »). Entrées des sorties (diffusion, enregistrement, tampon de relecture, caméra virtuelle) actives : texte et état suivis comme `sysTrayStream` et suivants (y compris les clés « Basic.Main.PreparingStream » / « Basic.Main.Connecting » qu'OBS affiche sans les traduire), tampon grisé sans tampon dans le profil, caméra grisée sans le filtre DirectShow ; un clic agit comme le bouton du dock |
| Traductions (choix de la langue) | Absent | interface en français seulement |
| Thèmes (Yami, Classique, Acri, Rachni, Grey, Light, Dark) | Fait | fichiers .obt/.ovt d'OBS lus (`ParseThemeMeta`, `ParseThemeVariables`, alias résolus, dépendances `FindThemes`), thèmes de l'utilisateur (`obs-studio/themes`), ancienne clé `CurrentTheme3` migrée ; Yami et ses six styles (Default, Acri, Classic, Grey, Light, Rachni) donnent la palette et le rayon des coins de l'interface ; System caché comme dans OBS ; les règles QSS propres à Qt ne s'appliquent pas à egui |
| Accessibilité : couleurs, densité, taille de police | Fait | couleurs (Paramètres > Accessibilité) ; densité (`getPaddingForDensityId` : marges, espacements, hauteur des contrôles) et taille de police (textes de l'interface) dans Paramètres > Apparence |

## 2. Bloc Scènes

| Fonction | Statut | Remarque |
|---|---|---|
| Liste des scènes, scène active | Fait | |
| Changer de scène au clic | Fait | |
| Ajouter, supprimer, renommer, dupliquer une scène | Fait | renommage sur place, suppression confirmée, annulable |
| Réordonner (glisser, flèches) | Fait | glisser-déposer animé, flèches, menu |
| Filtres de scène | Fait | Clic droit d'une scène > Filtres : la fenêtre Filtres d'OBS (voir « Filtres d'une source »), liste d'effets seule comme pour une source sans audio. Les filtres d'une scène s'appliquent à son rendu (ligne « Filtres vidéo »). |
| Transition propre à une scène, durée | Fait | Clic droit d'une scène > Forcer une transition (Aucune, les transitions de la collection, durée 50 à 20000 ms), rangée comme OBS dans `private_settings` (`transition`, `transition_duration`, 300 par défaut) sans étape d'annulation. OBS l'applique ; le passage au programme d'ici reste instantané tant qu'il n'y a pas de moteur de rendu. |
| Afficher dans la multivue | Fait | Case du clic droit d'une scène, rangée comme OBS (`show_in_multiview`, vrai par défaut) ; la multivue elle-même est la ligne « Multivue ». |
| Raccourcis de scène | Fait | « Passer à la scène » pour chaque scène (programme hors mode studio, aperçu en mode studio) et paire « Afficher / Cacher » pour chaque élément (`libobs.show_scene_item.<id>`), touches lues dans « hotkeys » de la scène ou du groupe, libellés suivis au renommage ; un appui ne crée pas d'étape d'annulation, comme OBS |
| Double-clic : transition en mode studio | Fait | |
| Mode grille | Fait | Afficher > Mode d'affichage des scènes (Liste / Grille), rangé dans user.ini (`gridMode`) ; en grille, cases de 154 px au plus qui se partagent la largeur (`recalculateGridSize`), pastille de la scène au programme, sélection et survol en fondu, double-clic, menu contextuel, renommage sur place, glisser-déposer en deux dimensions |

## 3. Bloc Sources

| Fonction | Statut | Remarque |
|---|---|---|
| Liste des éléments de la scène, groupes dépliables | Fait | |
| Icônes par type, indicateur de filtres | Fait | |
| Sélection, synchronisée avec l'aperçu | Fait | |
| Afficher / masquer un élément (œil) | Fait | enregistré dans la collection |
| Verrouiller un élément | Fait | |
| Ajouter une source (menu des types, existante ou nouvelle) | Fait | 13 types d'OBS et sources existantes ; la fenêtre Propriétés s'ouvre ensuite, pour les 13 types |
| Supprimer, renommer, dupliquer | Fait | dupliquer = Copier puis Coller (Dupliquer), comme OBS |
| Réordonner (glisser, flèches) | Fait | glisser-déposer animé (dans la scène ou le groupe), flèches, menu |
| Grouper, dégrouper | Fait | Clic droit > Grouper les éléments sélectionnés / Dissocier, portés de libobs (`obs_scene_insert_group`, `obs_sceneitem_group_ungroup`, `resize_group`, `get_ungrouped_transform`, `apply_group_transform`, `matrix4_inv`, ordre des additions de `vec4_dot`) : le groupe prend la place de l'élément le plus haut, rien ne bouge à l'écran, nom « Groupe », « Groupe 2 »… à saisir aussitôt ; dissocier renumérote et déplace les raccourcis Afficher/Masquer ; copies dégroupées réécrites à chaque enregistrement comme OBS. Les éléments d'un groupe se placent sur le canevas principal (`get_scene_dimensions`), corrigé au passage. Une seule source choisie à la fois (pas encore de sélection multiple) ; taille du groupe calculée avec les tailles connues de l'aperçu, OBS la recalcule à l'exécution. Pas de collection écrite par OBS avec groupes sous la main pour comparer octet par octet. |
| Propriétés d'une source | Fait | fenêtre d'OBS (aperçu, Valeurs par défaut, OK, Annuler, une étape d'annulation) ; couleur, image, diaporama, texte GDI+, média, navigateur, capture audio d'entrée et de sortie (périphérique rouvert aussitôt), captures d'écran, de fenêtre, de jeu et audio d'application (vraies listes de fenêtres et d'écrans, base de compatibilité d'OBS) avec les listes d'OBS ; webcam et carte d'acquisition (vrais périphériques DirectShow, résolutions, FPS et formats tirés de leurs capacités, sélection automatique d'OBS) ; les boutons Activer / Configurer la vidéo / Réglages des entrées attendent la capture DirectShow |
| Filtres d'une source | Fait | Fenêtre « Filtres pour « … » » d'`OBSBasicFilters` (`filters_dialog.rs`) ouverte par la barre Sources, le clic droit d'une source ou d'une scène et le menu d'une tranche du mixeur : listes « Filtres audio/vidéo » (ou « Filtres audio ») et « Filtres d'effets » selon les drapeaux de la source, menu Ajouter trié par nom avec la compatibilité d'OBS, nom demandé (vide ou pris refusé), œil, monter/descendre en sautant l'autre liste (`move_filter_dir`), renommage sur place (double-clic, F2), Supprimer confirmé, clic droit Dupliquer/Copier/Coller (`obs_source_copy_single_filter`), aperçu, propriétés du filtre, Valeurs par défaut confirmées ; tout écrit dans la collection avec l'étape d'annulation d'OBS. Les filtres audio suivent la collection et s'appliquent au son mesuré. |
| Interagir (navigateur, fenêtre) | Absent | |
| Transition d'affichage / de masquage | Fait | Clic droit : Transition à l'affichage / de masquage comme `CreateVisibilityTransitionMenu` (Aucune et les 7 types d'obs-transitions dans leur ordre, nom « Source Transition à l'affichage », durée 50 à 20000 ms sans étape d'annulation, Copier, Coller avec `obs_source_duplicate`, Propriétés), rangées dans `show_transition` / `hide_transition` avec les lignes d'annulation d'OBS. Propriétés des transitions réglables portées d'obs-transitions (balayage, glissement, stinger avec cache de piste, fondu vers couleur, balayage luma et ses 34 images) ; un type réglable choisi ouvre sa fenêtre, comme OBS. L'aperçu les jouera avec le moteur de rendu. |
| Mode de fusion, filtre de mise à l'échelle, désentrelacement | Fait | Clic droit d'une source à image : Filtre de mise à l'échelle (6), Mode de fusion (7), Méthode de fusion (2), Désentrelacement (9 modes et ordre des champs, vidéo asynchrone seulement), libellés et lignes d'annulation d'OBS ; rangés dans l'élément (`scale_filter`, `blend_type`, `blend_method`) et la source (`deinterlace_mode`, `deinterlace_field_order`). OBS les applique ; l'aperçu d'ici les appliquera avec le moteur de rendu (ligne « Rendu vidéo des scènes »). |
| Couleur de l'élément | Fait | Clic droit d'une source > Définir la couleur : Effacer, Couleur personnalisée (sélecteur saturation/luminosité, teinte, opacité, code `#aarrggbb`, aperçu en direct sur la ligne, Annuler rend l'ancienne), 8 pastilles d'OBS à 33 %. Rangée dans `private_settings` (`color-preset`, `color`) comme OBS ; une étape d'annulation par choix. |
| Barres d'outils contextuelles par type (média, texte, image, capture…) | Partiel | Barre Sources d'OBS (`context_bar.rs`) : nom, Propriétés, Filtres, réduite à 740 et 600 px ; audio (Périphérique), fenêtre, écran, capture de jeu (Mode, Fenêtre), caméra (Activer/Désactiver), image (fichier, Parcourir), couleur, texte (police, couleur, texte) ; chaque modification annulable ; contrôles média d'une source média locale ou d'un diaporama (ligne suivante ; rien pour un flux réseau, comme `is_network_media_source`). Restent Actualiser du navigateur et Interagir, qui attendent le moteur du navigateur. |
| Contrôles média (lecture, pause, avance) | Fait | `MediaControls` d'OBS (`media_ui.rs`) dans la barre Sources : Lecture / Pause / Redémarrer selon l'état (infobulles d'OBS), Précédent et Suivant pour les listes (diaporama), Arrêter, curseur de position sur 1024 crans (clic absolu, pause pendant le glissement, position envoyée toutes les 100 ms puis au relâchement, reprise si la lecture tournait, temps sous le pointeur), temps écoulé / durée ou temps restant au clic (`MediaControlsCountdownTimer` de user.ini), « --:--:-- » à l'arrêt, numéro de diapositive / total pour un diaporama ; touches du widget (Espace, R, flèches ±5 s). Vérifié en test : clic sur Arrêter puis Redémarrer d'une vraie lecture |

## 4. Aperçu et éditeur

| Fonction | Statut | Remarque |
|---|---|---|
| Rendu vidéo des scènes | Fait | moteur wgpu (obs-video) : couleur, image, texte, scènes imbriquées et groupes, transformations, recadrage, alpha prémultiplié comme libobs ; les autres sources ont leur ligne |
| Images et couleurs dans l'aperçu | Fait | rendues par le moteur vidéo, plus par l'interface |
| Cadres de sélection, placés au calcul près du C | Fait | |
| Déplacer, redimensionner, tourner, rogner à la souris | Fait | huit poignées (proportions gardées, Maj les libère), poignée de rotation (aimantée à 45°, Maj : 15°, Ctrl : libre), Alt + poignée rogne, flèches (Maj : 10 px) ; une capture sans cadre n'a pas de taille avant le moteur vidéo |
| Magnétisme (bords, centre, sources) | Fait | réglages `[BasicWindow]` de `user.ini`, guides en pointillés, Ctrl le coupe |
| Guides d'espacement | Fait | « Afficher les guides d'alignement des pixels » (`SpacingHelpersEnabled`, allumé par défaut) : quatre traits de l'élément choisi vers les bords du canevas avec « N px » en gras blanc cerné de noir ; côtés échangés selon le retournement et la rotation par pas de 90° à partir de 45° (rotation du groupe comprise), calcul flottant d'OBS (`previewCX` entier, troncature) ; masqués si l'élément ou son groupe est verrouillé |
| Barre de l'élément (position, taille, rotation, rognage) | Fait | position, taille (ou cadre) et rotation modifiables ; rognage dans la fenêtre Transformer |
| Fenêtre Transformer | Fait | position, rotation, taille, alignement, type et alignement du cadre, rognage, réinitialiser |
| Mode studio : aperçu et programme côte à côte | Fait | |
| Mode studio : transition rendue | Fait | TransitionToScene : copie privée (dupliquer la scène / les sources), échange des scènes, transition forcée par scène, blocage pendant une transition ; testé |
| Canevas vertical (deuxième canevas) | Absent | |
| Multivue | Fait | `multiview.rs` : les dix dispositions de `MultiviewLayout` avec les mesures de `Multiview.cpp` (cases, bordures de 6 px, couleurs : programme rouge, aperçu vert en mode studio, fond gris), scènes dans l'ordre sauf « Afficher dans la multivue » décoché, étiquettes centrées (taille `h / 9.81`), zones sûres sur l'aperçu (`MultiviewDrawAreas`), noms (`MultiviewDrawNames`) ; clic sur une scène = aperçu (`MultiviewMouseSwitch`), double-clic en mode studio = programme (`TransitionOnDoubleClick`). Vérifié sur le vrai programme |
| Zoom de l'aperçu | Fait | voir Mise à l'échelle de l'aperçu |
| Clic droit dans l'aperçu, Activer l'aperçu | Fait | menu de `CreateSourcePopupMenu` : Ajouter une source, Activer l'aperçu (grisé en mode studio), Verrouiller la prévisualisation, Mise à l'échelle de l'aperçu, puis le menu de l'élément sous le clic (choisi au passage). Aperçu désactivé : message d'OBS, clic droit pour le rallumer, rangé dans `PreviewEnabled` de user.ini. « Ouvrir le projecteur pour la Prévisualisation » (écrans, « Nouvelle fenêtre ») et, avec une source choisie, son projecteur. |
| Zones de sécurité | Fait | Paramètres > Général > Aperçu > « Afficher les zones sûres (EBU R 95) » (`ShowSafeAreas`) : marges d'action 3,5 %, de titres 5 %, zone 4:3 à 16,25 %, trois traits de 10 % au milieu des bords, gris D0D0D0 d'un pixel, comme `InitSafeAreas` |
| Débordement des sources hors du canevas | Fait | motif rayé d'OBS (`overflow.png`, une répétition par 96 pixels du cadre) sous le canevas pour l'élément choisi, groupes compris ; « Masquer le débordement », « Débordement toujours visible », « …même si la source est invisible » (`OverflowHidden`, `OverflowAlwaysVisible`, `OverflowSelectionHidden`) ; rien quand l'aperçu est verrouillé, comme `DrawOverflow` |

## 5. Audio

| Fonction | Statut | Remarque |
|---|---|---|
| Mixeur horizontal / vertical, catégories Global / Actif | Fait | |
| Vumètres (crête, crête vraie, décroissance du profil) | Fait | calculs au bit près du C |
| Faders (courbe d'OBS), sourdine | Fait | |
| Capture des périphériques d'entrée et de sortie | Fait | WASAPI par cpal |
| Audio d'une application | Absent | |
| Audio des médias, du navigateur, des captures de jeu | Partiel | médias : le son décodé passe par la même chaîne que les périphériques (`audio.rs`, `Sink` : balance et mono, filtres audio de la source, vumètre, pistes des sorties, écoute), à la fréquence × vitesse comme `mp_media_next_audio` ; la tranche du mixeur passe à « Mesuré en direct » au premier paquet (vérifié en test : 48 kHz, 2 canaux). Restent le navigateur et la capture de jeu, avec leurs moteurs (lignes plus bas) |
| Filtres audio : gain, polarité, noise gate, compresseur, limiteur, expandeur, compresseur ascendant, égaliseur, RNNoise | Fait | |
| Chaîne latérale du compresseur | Fait | Source cherchée par son nom toutes les 3 s (`compressor_tick`), audio filtré avant volume (silence si coupée) ; au bit près contre le C (banc : captures, coupures, changements de source). Écart : chaque source garde sa fréquence (libobs les ramène à celle de la sortie) et un canal absent reprend le premier |
| Suppression du bruit Speex, NVIDIA Broadcast | Absent | |
| VST 2 / VST 3 | Absent | |
| Rééchantillonnage (hors 48 kHz) | Fait | `audio-resampler-ffmpeg.c` repris avec le swresample d'OBS (dispositions d'OBS, matrice mono de libobs) : sources vers la fréquence et les canaux du profil pour les sorties ; RNNoise hors de 48 kHz passe par 48 kHz et revient comme `process_rnnoise` (testé à 44,1 kHz) |
| Propriétés audio avancées | Fait | tout modifiable et enregistré avec les libellés d'annulation d'OBS ; balance (loi du sinus) et mono forcé appliqués au son capté comme libobs ; décalage de synchronisation et pistes appliqués aux sorties (silence ajouté ou son en attente retiré au changement) ; l'écoute a sa ligne |
| Écoute (monitoring) vers un casque | Fait | `monitoring-mix.c` de cette version d'OBS : son après filtres, volume du curseur (la sourdine ne coupe pas l'écoute, comme le C), mélange borné à ±1, vers `[Audio] MonitoringDeviceId` (« default » suivi) ; une capture de sortie du même périphérique n'est pas écoutée et, active, retire les sources écoutées de ses pistes (`should_silence_monitored_source`) |
| Appuyer pour parler / pour couper | Fait | `source_muted` porté (délais compris) et appliqué au son capté ; raccourcis audio de libobs (couper/restaurer, surveillance, appuyer pour couper/parler) chargés depuis la collection et lus par le fil clavier toutes les 25 ms ; activation et délais dans Paramètres > Audio, touches dans Paramètres > Raccourcis |
| Pistes 1 à 6 vers les sorties | Fait | chaque capture va dans un bus à six pistes (volume, sourdine, appuyer-pour-parler, pistes et décalage de la tranche ; comme dans cette version d'OBS, une source écoutée part aussi dans les pistes) ; chaque piste choisie dans le profil devient un flux audio du fichier (test : deux pistes AAC) |
| Mixeur par scène avec fondu (demandé) | Fait | bouton « lier » sur chaque tranche : la scène au programme retient le volume de la source (rangé dans « private_settings » de la scène, qu'OBS garde sans le lire) ; quand une autre scène passe au programme (clic, raccourci, transition du mode studio), ses sources liées glissent vers leur volume en fondu (courbe du curseur, accélère puis ralentit), sans étape d'annulation ; durée du fondu par scène dans Options du mixeur (par défaut celle de la transition) ; toucher le curseur pendant un fondu l'arrête, et une source liée garde le nouveau volume |
| Volumes et sourdines enregistrés dans la collection | Fait | annulables |

## 6. Transitions

| Fonction | Statut | Remarque |
|---|---|---|
| Choix de la transition, durée | Fait | enregistrés dans la collection |
| Coupure, fondu, glissement, balayage, fondu vers une couleur, luma | Fait | shaders d'obs-transitions portés en WGSL, 34 images luma intégrées, courbes cubic_ease_in_out et smoothstep ; vérifiés sur le GPU. Son du programme (`obs_transition_audio_render`) : les sources de scène de A, puis pendant une transition celles de A et de B pondérées par le `mix_a` / `mix_b` de chaque transition (une source présente des deux côtés compte deux fois, comme dans libobs), réévalué à chaque image ; les sources globales restent à 1, une scène hors du programme se tait |
| Stinger (vidéo) | Fait | `transition-stinger.c` porté (`stinger.rs`) : une vidéo privée par stinger de la collection, des transitions d'éléments et de l'aperçu des propriétés, ouverte au chargement en mode stinger (`request_preload` : image d'attente donnée à la demande par `preload_first_frame` à la fin de chaque transition) ; durée fixe = vidéo + 250 ms (ou cache plus long), point de transition en millisecondes ou en images (`get_nb_frames` : `nb_frames` du flux, sinon estimé par `avg_frame_rate`), borné à [0,001 ; 0,999] ; même stinger relancé : la vidéo repart du début. Rendu : A puis B au point de transition sous la vidéo étirée au canevas ; cache de piste côte à côte, empilé, fichier séparé ou masque seul (shader `stinger_matte_transition.effect` porté en WGSL : luminance Rec. 709, inversion, fondu non linéaire), moitié stinger rendue dans une texture comme `stinger_texrender`, B affiché quand la vidéo du cache est finie (`matte_rendered`). Son : la vidéo part dans toutes les pistes à volume 1, et vers l'écoute avec « Monitoring audio » ; A et B suivent « fondu sortant puis entrant » (`mix_a_fade_in_out` / `mix_b_fade_in_out`) ou « fondu enchaîné ». « Précharger la vidéo en RAM » : vidéo décodée entière en mémoire à l'ouverture (`full_decode`). Vérifié en test réel (FFV1 avec alpha + AAC) : vidéo par-dessus, A puis B au point (500 ms d'une vidéo d'une seconde), son reçu, fin à 1 250 ms ; cache de piste préchargé (haut : arrivée, bas : départ) ; shader vérifié sur le GPU |
| Ajouter, renommer, supprimer, propriétés | Fait | dock comme OBS (nom libre « (2) », avertissements, confirmation), propriétés avec aperçu A/B et « Prévisualiser la transition » |
| Transitions rapides du mode studio | Fait | Coupure, Fondu, Fondu au noir (aller-retour, prevFTBSource), menus + et ▾, durées, barre en T manuelle (couple, annulation, fin), raccourcis « Transition rapide : … » lus et écrits dans la collection |

## 7. Commandes et sorties

| Fonction | Statut | Remarque |
|---|---|---|
| Démarrer / arrêter le streaming | Fait | bouton « Commencer le streaming » du dock Commandes et ses états d'OBS (« Préparation... » pendant le calcul du plan hors de l'interface, « Connexion en cours... », « Arrêter le streaming », « Arrêt du stream... », menu démarrer / arrêter / « Arrêter le streaming (immédiatement) » quand un délai est réglé) ; questions d'OBS dans l'ordre (`NoSourcesConfirmation`, « Configuration du Stream manquante » avec « Ouvrir les paramètres », `ConfirmBWTest` d'un compte connecté, `WarnBeforeStartingStream`, `WarnBeforeStoppingStream`) ; erreurs d'OBS (« Impossible de démarrer le streaming », « Échec de la connexion », « Erreur d'encodage ») ; raccourcis « Commencer / Arrêter le streaming » et « Arrêter le streaming (immédiatement) » avant ceux de l'enregistrement ; démarrage et arrêt de l'enregistrement avec la diffusion (`RecordWhenStreaming`, `KeepRecordingWhenStreamStops`) ; requêtes WebSocket. Test de bout en bout : bouton, confirmation, serveur RTMP local qui reçoit l'image H.264 et le son AAC, arrêt |
| Démarrer / arrêter l'enregistrement, pause | Fait | bouton du dock Commandes et bouton pause quand l'enregistrement est pausable (`UpdateIsRecordingPausable`) ; confirmation d'arrêt (`WarnBeforeStoppingRecord`) ; raccourcis d'OBS (démarrer/arrêter, pause/reprise, fractionner) ; nom par `os_generate_formatted_filename` et `GetOutputFilename` ; arrêt sous 50 Mo libres (`CheckDiskSpaceRemaining`) ; avis « Enregistrement sauvegardé » ; images en retard comptées et dupliquées comme libobs ; vérifié par un vrai fichier décodé (test `enregistrement_reel`) |
| Tampon de relecture, sauvegarde | Fait | `replay_buffer` d'obs-ffmpeg-mux porté (`replay.rs`) : paquets gardés en mémoire, purgés image clé par image clé au-delà de `RecRBTime` et de `RecRBSize` (seulement avec un préréglage d'enregistrement en simple, seulement sans débit fixe en avancé, comme OBS), au moins trois images clés gardées ; « Sauvegarder la relecture » écrit ce qui précède le clic (horodatages ramenés à zéro piste par piste, rangés par `dts`), nom « Replay » + format des enregistrements, écrasé s'il existe, pendant que le tampon continue ; mêmes encodeurs, pistes et conteneur que l'enregistrement du profil (hybride écrit en MP4 / MOV ordinaire) ; bouton du dock et bouton de sauvegarde, « Tampon de relecture sauvegardé dans '…' », conversion automatique (`AutoRemux`), raccourcis démarrer / arrêter et « Sauvegarder la relecture » (ancien `ReplayBuffer.Save` repris), démarrage et arrêt avec la diffusion (`ReplayBufferWhileStreaming`, `KeepReplayBufferStreamStops`), requêtes WebSocket. Différence : OBS partage les encodeurs de l'enregistrement, ici le tampon a les siens (une pause de l'enregistrement ne l'empêche donc pas de sauvegarder). Test de bout en bout : bouton, deux secondes, sauvegarde, fichier relu (H.264 et AAC) puis converti en MP4 |
| Caméra virtuelle | Fait | `obs-platform/src/vcam.rs` : file en mémoire partagée « OBSVirtualCamVideo » de `shared-memory-queue.c` (en-tête, trois images NV12 alignées sur 32 octets, horodatage, états démarrage / prête / arrêt, refus si la file est déjà tenue) que lit le filtre DirectShow « OBS Virtual Camera » installé avec OBS ; la sortie existe seulement quand ce filtre est inscrit (`vcam_installed`). `vcam.rs` : image à la taille de sortie et à la cadence du profil, convertie en NV12 comme le GPU d'OBS (matrices de `video-matrices.c`, chroma à gauche de `PS_UV_Wide`, plage limitée ; 709 quand OBS passe par son convertisseur), `obs-virtualcam.txt` écrit pour le filtre. Dock Commandes : « Démarrer / Arrêter la caméra virtuelle » et sa roue, « Aucune source », échec « Échec du démarrage de la caméra virtuelle » ; raccourcis `OBSBasic.StartVirtualCam` / `StopVirtualCam` après le tampon de relecture ; zone de notification ; obs-websocket (`GetVirtualCamStatus`, `ToggleVirtualCam`, `StartVirtualCam`, `StopVirtualCam`, `VirtualcamStateChanged`) ; journaux d'OBS. Vérifié : le vrai filtre relu par FFmpeg (DirectShow) rend exactement les octets écrits, et l'application lancée envoie le programme (gris D1 → Y 195, chroma 128) jusqu'à FFmpeg |
| Encodeurs x264, NVENC, AMF, QuickSync, AV1 | Partiel | x264, NVENC (H.264, HEVC, AV1), AMF (H.264, HEVC, AV1), SVT-AV1 et AOM AV1 par le FFmpeg livré avec OBS, réglages du profil traduits (débit, CRF/CQP, préréglage, profil, images clés, images B, x264opts) ; QuickSync manque (plugin `obs-qsv11` non repris, refusé avec un message) |
| RTMP, RTMPS, SRT, RIST, WHIP | Partiel | par le FFmpeg d'OBS (`streaming.rs`, `encode.rs`) : services de la liste (serveur « auto » de Twitch et d'Amazon IVS par leur API d'ingest, Nimo, SHOWROOM, Dacast), « Personnalisé... » avec identifiants, réglages recommandés du service appliqués comme `apply_video_encoder_settings`, test de bande passante Twitch ; RTMP (`rtmp_app`, `rtmp_playpath`), SRT (clé en `streamid`, mot de passe en `passphrase`), RIST (clé en secret partagé chiffré), RTMPS. Vérifiés contre de vrais serveurs locaux : RTMP, RTMPS (derrière un terminateur TLS au certificat auto-signé), SRT, RIST chiffré. WHIP (muxer `whip`, Opus, sans images B) est écrit mais pas encore vérifié faute de serveur WHIP |
| Enregistrement MP4 / MKV / MOV / FLV, hybride, découpage, remux | Fait | MKV, MP4, MOV, FLV, MPEG-TS, HLS, fragmentés ; hybride écrit en fragments puis réécrit en fichier ordinaire à la fermeture ; découpage par durée, taille ou à la main (nouveau fichier qui commence sur une image clé) ; remux automatique en MP4 (`SetupAutoRemux`) ; mode FFmpeg personnalisé (fichier) ; sans perte (UT Video + PCM en AVI) |
| Multipiste vidéo (Twitch Enhanced Broadcasting) | Absent | |
| Délai de diffusion, reconnexion | Fait | logique de `rtmp-stream.c` et `obs-output-delay.c` : délai `DelaySec` (paquets retenus, arrêt après le délai, `DelayPreserve` à la reconnexion), abandon des images sous congestion (seuils 700 / 900 ms et priorités d'OBS), reconnexion après `RetryDelay` multiplié par 1,5 à chaque essai (plafond 15 min), `MaxRetries` essais, reprise sur une image clé. Tests : file sous congestion, délai puis arrêt, reprise sur image clé, et reconnexion réelle (un relais coupe la connexion en pleine diffusion, un second serveur reçoit la suite) |
| Statistiques de diffusion (images perdues, rendu, encodage) | Fait | trames perdues (réseau) et congestion de la sortie, images manquées à cause d'un retard de rendu, images ignorées à cause d'un retard d'encodage (comptées à part, comme `MissedFrames` et `SkippedFrames`), octets et débit ; barre d'état, bloc Statistiques et `GetStreamStatus` |

## 8. Paramètres

OBS : 9 pages (Général, Apparence, Diffusion, Sortie, Audio, Vidéo, Raccourcis,
Accessibilité, Avancé), environ 100 options. Version Rust : une page
« Réglages » avec les neuf pages d'OBS modifiables et un résumé du profil en lecture seule.

| Page | Statut | Remarque |
|---|---|---|
| Général (confirmations, projecteurs, magnétisme, zone de notification, multivue…) | Fait | page Général d'OBS complète, dans son ordre : Général (langue — liste de `locale.ini` de l'OBS installé triée par nom, langue déduite comme `InitLocale` avec les langues préférées de Windows ; statistiques au démarrage, qui ouvrent ici la page Statistiques ; masquer les fenêtres aux captures, `SetWindowDisplayAffinity`, fenêtres détachées comprises), Mises à jour (canaux de `updates/branches.json` + « Stable », textes d'OBS, canal caché ou désactivé gardé grisé, vérification au démarrage — global.ini), Sortie (confirmations au démarrage / à l'arrêt du stream et à l'arrêt de l'enregistrement, toujours réécrites comme OBS ; enregistrer / relecture pendant un stream et les garder, cases grisées selon la case liée et le tampon de relecture de la page Sortie), alignement magnétique (l'aperçu suit aussitôt), Projecteurs, Zone de notifications (options grisées sans « Activer »), Aperçu (débordement ×3, zones sûres, guides), Importateurs, Mode studio (transition au double-clic, disposition verticale, étiquettes), Multiview (clic, noms, zones sûres, dix dispositions avec leurs valeurs) ; défauts d'`InitUserConfigDefaults`, user.ini / global.ini / basic.ini écrits comme `SaveGeneralSettings`. Ce logiciel reste en français ; projecteurs, zone de notification et multiview agissent ici ; les confirmations de sortie agiront avec la sortie (ligne dédiée) |
| Apparence (thème, densité, police) | Fait | page d'OBS : thème, style (« Aucun style disponible »), taille de la police 8 à 12, densité Classique / Compacte / Normale / Confortable, avertissement si le style ne s'en sert pas ; le thème s'applique dès qu'il est choisi et « Annuler » rend l'ancien ; `[Appearance]` de user.ini écrit comme `SaveAppearanceSettings` (Theme seulement s'il change) |
| Diffusion (service, serveur, clé, connexion du compte) | Fait | page Stream (flux) d'OBS : services de rtmp-services (`services.json` à jour de `plugin_config` sinon celui d'OBS, anciens noms, « Afficher tout... », « Personnalisé... », WHIP), serveurs (Auto, cache des serveurs Twitch / Amazon IVS, serveur personnalisé), clé masquée avec Afficher / Masquer, liens « Récupérer la clé de stream » et « En savoir plus », authentification du serveur personnalisé, vidéo multipiste, couches WHIP, valeurs recommandées et confirmation pour les ignorer ; `service.json` écrit comme `SaveStream1Settings` + `rtmp_common_update`, `[Stream1]` seulement ce qui change. Contrôles d'OBS au changement de service : encodeur refusé par le service (`ServiceSupportsCodecCheck`, question « Encodeur incompatible », replis `get_simple_fallback` / `get_adv_fallback` / audio, retour au service précédent sur Non) et résolution ou débit imposés (`UpdateResFPSLimits`, question dès l'ouverture si besoin, sortie limitée aux résolutions du service, débits au-delà du maximum et types entier / fraction grisés, Non ⇒ service précédent ou recommandations ignorées). Compte lié dans OBS (`[Auth] Type`) repris quand le service le porte : clé masquée, « Déconnecter le compte » appliqué tout de suite, test de bande passante (`bwtest`) et extensions du chat Twitch (`AddonChoice`), chaîne YouTube. Lier un nouveau compte se fait dans OBS : il faut les identifiants d'application que les versions officielles reçoivent à la compilation (`TWITCH_CLIENTID`…), absents des sources ; une version d'OBS compilée sans eux n'a pas ce bouton non plus |
| Sortie (simple / avancé, encodeurs, enregistrement, relecture) | Fait | page Sortie d'OBS complète : mode Simple (débits, encodeurs selon ceux chargés par OBS — section « Available Encoders » de son dernier journal — et les codecs du service, pré-réglages x264 / QSV / NVENC / AMD, paramètres personnalisés, piste de VOD Twitch, chemin, qualité avec confirmation « sans perte », formats grisés selon les codecs, pistes, muxer, tampon de relecture avec estimation mémoire) et mode Avancé (Streaming, Enregistrement Standard, Audio, Tampon de relecture) ; propriétés des encodeurs modifiables comme `CreateEncoderPropertyView` (x264, NVENC avec les capacités du GPU lues par `obs-nvenc-test`, QSV avec la conversion des anciens réglages, AMF, SVT-AV1, AOM AV1), `streamEncoder.json` / `recordEncoder.json` écrits comme `WriteJsonData` (fichier repris quand on revient à l'encodeur enregistré) ; sortie personnalisée FFmpeg avec les vraies listes de formats et d'encodeurs du FFmpeg livré avec OBS (`av_muxer_iterate`, `av_codec_iterate`, `av_codec_get_tag`, encodeur par défaut, « Désactiver l'encodeur », « Afficher tous les codecs », réglages grisés), `FFFormat`, `FFFormatMimeType`, `FFExtension` et encodeurs réécrits comme `SaveFormat` / `SaveEncoder` ; vidéo multipiste cochée ⇒ notice et réglages pris en main grisés (`update_simple_output_settings`, `update_advanced_output_settings`, pistes audio) ; écrit comme `SaveOutputSettings`, Appliquer bloqué comme `QueryAllowedToClose` |
| Audio (fréquence, canaux, périphériques globaux, vumètres) | Fait | page portée d'OBS, dans son ordre (Général, Périphériques audio globaux, VU-mètre, Avancé, Raccourcis clavier) : fréquence et canaux (message de redémarrage, confirmation du multicanal), six périphériques globaux (`ResetAudioDevice` : création « Mic/Aux (2) », changement, retrait), vumètres appliqués aux tranches ouvertes, groupe Avancé (`audioAdvGroupBox`) : périphérique de monitoring (« Par défaut » + sorties WASAPI actives, identifiant inconnu gardé en tête et grisé comme `SetInvalidValue`, nom et identifiant écrits ensemble), « Désactiver l'atténuation audio de Windows » (appliquée aussitôt par `IAudioSessionControl2::SetDuckingPreference`, au démarrage et rendue à la fermeture comme OBS), tampon faible latence (user.ini) ; appuyer-pour-couper/parler et délais par source. Le monitoring lui-même attend l'écoute (ligne dédiée) |
| Vidéo (résolutions, filtre de réduction, images/s) | Fait | page portée d'OBS : écrans réels, réductions proposées et sortie la plus proche, format d'image, filtre indisponible à résolution égale, trois modes d'images/s ; seules les valeurs touchées sont écrites dans basic.ini ; le canevas suit la base comme libobs |
| Raccourcis | Fait | raccourcis de l'interface ayant une action ici (activer / désactiver le mode studio, Transition : [Hotkeys] de basic.ini, ancien nom TogglePreviewProgram repris), des scènes (passer à la scène, afficher / cacher chaque élément) puis audio de chaque source, ceux des diaporamas et des sources média (Relancer, Lecture / Pause, Arrêter, rangés avec ceux du son de la même source), dans l'ordre d'OBS (paires marquées « * » avec leur infobulle) ; saisie au clavier avec modificateurs et aux boutons de souris (milieu, latéraux) ; plusieurs combinaisons par action (+ / − / effacer), filtre par nom et par touche, doublons signalés sauf entre membres d'une paire ; Appliquer écrit les touches et recharge le gestionnaire. Les raccourcis de diffusion (paire et arrêt immédiat), d'enregistrement, du tampon de relecture et des transitions rapides sont là, dans l'ordre d'OBS ; ceux du tampon de relecture (démarrer / arrêter, sauvegarder) aussi ; ceux de la caméra virtuelle aussi (quand le filtre d'OBS est installé, comme `vcamEnabled`) ; ceux de capture d'écran s'ajouteront avec cette fonction (ligne Absent ailleurs) |
| Accessibilité | Fait | « Utiliser des couleurs différentes », préréglages Par défaut / Daltoniens / Personnalisé, 9 couleurs (sélection, rognage, survol, 6 bandes du vumètre) avec « Sélectionner une couleur » ; rangées dans [Accessibility] de user.ini comme `SaveA11ySettings` (entiers 0xAABBGGRR) ; l'aperçu (cadre choisi, côtés rognés en tirets, survol, guides d'espacement) et les vumètres changent aussitôt. Sans la case : couleurs du thème Yami |
| Avancé (priorité, rendu, couleurs, cache, réseau, remux auto) | Fait | page Avancé d'OBS, groupes et libellés du .ui : Général (priorité du processus, avertissement à la fermeture), Vidéo (rendu Direct3D 11 / OpenGL si déjà choisi, format, espace et gamme de couleurs, blanc SDR 80–480 nits, crête HDR 400–10000 nits, avertissement `UpdateColorFormatSpaceWarning`), Enregistrement (format du nom avec infobulle des codes, caractères `<>:"\|?*` retirés, suggestions de `FilenameFormatting.completer`, écraser, préfixe / suffixe du tampon, remux automatique avec « (enregistrer en MKV) » si MP4/MOV), Retard du stream (durée et préservation actives avec la case, mémoire estimée comme `MakeMemorySizeString` : débit du mode simple ou de l'encodeur + piste `TrackIndex`), Reconnexion automatique, Carte réseau (seulement pour un protocole RTMP, sinon le message d'OBS : famille d'IP, « Lier à » avec les adresses réelles des cartes actives comme `netif_get_addrs`, adresse inconnue gardée grisée, optimisations réseau, régulation TCP active avec elles, débit dynamique), Sources (accélération du navigateur), Raccourcis clavier (comportement selon le focus) ; message de redémarrage pour le rendu et l'accélération ; défauts d'`InitGlobalConfigDefaults` / `InitUserConfigDefaults` / `InitBasicConfigDefaults` ; écrit comme `SaveAdvancedSettings` (global.ini : priorité et accélération toujours, le reste s'il change ; user.ini ; basic.ini seulement ce qui change). Effets ici : rendu « OpenGL » ⇒ interface dessinée en OpenGL (glow) au lancement, « Direct3D 11 » ⇒ wgpu ; focus des raccourcis appliqué au fil des raccourcis selon la fenêtre active (`ResetHotkeyState`) ; atténuation de Windows (page Audio). Comme OBS 32, la priorité ne s'applique (`SetPriorityClass`) que pendant une sortie active : elle attend les sorties |
| Enregistrer un réglage | Fait | les neuf pages d'OBS (Général, Apparence, Stream (flux), Sortie, Audio, Vidéo, Raccourcis, Accessibilité, Avancé) : Appliquer / Annuler, refusé tant qu'OBS est ouvert ; basic.ini, user.ini, global.ini, service.json et fichiers des encodeurs écrits comme OBS |

## 9. Fenêtres et dialogues d'OBS

| Fenêtre | Statut | Remarque |
|---|---|---|
| Propriétés d'une source | Fait | 13 types sur 13 ; double-clic, clic droit, roue de la barre, double-clic dans l'aperçu, menu d'une tranche du mixeur |
| Filtres (audio et vidéo) | Fait | voir Bloc Sources > Filtres d'une source |
| Transformer | Fait | voir Aperçu et éditeur |
| Interagir | Absent | |
| Ajouter une source | Absent | |
| Propriétés audio avancées | Fait | voir Audio |
| Statistiques | Fait | interface, disque (durée restante pendant l'enregistrement), carte « Sorties » d'OBS : diffusion (« EN DIRECT » ou « Reconnexion en cours », trames perdues x / total (%), données transmises, débit) et enregistrement (état, données écrites, débit) ; images ignorées (retard d'encodage) et manquées (retard de rendu) de la sortie active |
| Journal (voir, envoyer) | Fait | visionneuse du journal actuel (relu en direct) ; envoi du journal actuel, du précédent et du dernier rapport de plantage sur le service d'OBS (`LogUploadDialog` : confidentialité, attente, adresse à copier, analyseur, réessayer ; adresse du rapport gardée comme `[CrashHandler]`) |
| Remux | Fait | Fichier > Convertir des enregistrements (`OBSRemux`) : file d'OBS (ligne d'insertion, chemins saisis ou choisis, plusieurs fichiers d'un coup, X pour retirer), cible proposée comme `checkInputPath` (`.mp4`, ou `.remuxed.<ext>` pour MP4 / MOV), dépôt de fichiers et de dossiers (vidéos des sous-dossiers), remplacement confirmé, progression, arrêt confirmé (conversion en pause pendant la question), états terminé / erreur / chemin introuvable, effacer terminés / tout ; conversion de `media-remux.c` portée sur le FFmpeg d'OBS (copie des flux, étiquette `hvc1` du HEVC, 5 canaux en 4.1, paquets non valides sautés), vérifiée sur H.264 / AAC et HEVC 5 canaux |
| Fichiers manquants | Fait | au chargement et par Collection de scènes > Vérifier les fichiers manquants : détection des greffons d'OBS (image, média local, diaporama, VLC, textes lus d'un fichier, masque, LUT, stinger), nouveau fichier par ligne (les voisins du même dossier proposés), recherche dans un dossier (trois niveaux sans trouvaille), effacement, Appliquer en une étape d'annulation ; `--disable-missing-files-check` |
| Importateur (OBS Studio, OBS Classic, Streamlabs, XSplit) | Fait | les quatre importateurs d'OBS portés à l'identique (détection dans l'ordre d'OBS, noms proposés, raccourcis et filtres Streamlabs, XML XSplit à la résolution de base, format `.xconfig` de Classic), `TranslateOSStudio` et chemins relatifs ; fenêtre d'OBS : recherche aux emplacements connus (question à la première ouverture, réglage dans Paramètres > Général > Importateurs), Parcourir, glisser-déposer de fichiers ou dossiers, application détectée, nom modifiable. OBS n'a pas d'importateur Twitch Studio |
| Assistant de configuration automatique | Absent | |
| À propos, mises à jour, nouveautés | Fait | À propos : version, liens de soutien, auteurs (AUTHORS) et licence (COPYING) ; mises à jour (releases `rust-vX.Y.Z` du dépôt : recherche manuelle et au démarrage tous les 4 jours selon `EnableAutoUpdates`, « Me le rappeler ultérieurement », « Ignorer la version », téléchargement vérifié par SHA-256, programme remplacé et relancé), « Vérifier l'intégrité du fichier » (empreinte du programme comparée à la version publiée, retéléchargé s'il diffère), « Nouveautés » (notes de la version, montrées une fois après une mise à jour) et « Notes de version » (`updates.rs`) |
| Gestionnaire de plugins | Absent | |
| Caméra virtuelle (réglages) | Fait | fenêtre « Caméra virtuelle » d'OBS (`OBSBasicVCamConfig`) : Type de sortie (Programme (par défaut), Aperçu, Scène, Source), Sélection de sortie (scènes dans l'ordre de la liste, sources ayant une image par ordre alphabétique, « Aucune sélection pour ce type de sortie » grisée), avertissement « La caméra virtuelle sera redémarrée… » quand le type quitte ou rejoint le programme pendant qu'elle tourne, puis arrêt et redémarrage 100 ms après (`RestartingVirtualCam`) ; une source seule est centrée et ajustée au canevas comme la scène privée `vcam_source` ; rangé dans la collection (`virtual-camera` : `type2`, `scene` ou `source`, anciennes clés `type` / `internal` relues), réécrit à chaque enregistrement comme `SaveProjectNow`. Vérifié par le test réel (passage à la scène B vide : noir, Y 16) |
| Docks navigateur personnalisés | Fait | le dialogue « Docks Internet personnalisés » (voir la ligne de la section 1) |
| Actions YouTube (titre, planification) | Absent | |

## 10. Types de sources (plugins Windows d'OBS)

| Source | Statut | Remarque |
|---|---|---|
| Capture d'écran | Fait | `screen.rs`, `wgc.rs` (`duplicator-monitor-capture.c`, `d3d11-duplicator.cpp`, `winrt-capture.cpp`, `cursor-capture.c`) : DXGI (duplication partagée par écran, image opaque, rotation, curseur couleur, masqué ou monochrome inversé), WGC (pool « free-threaded », curseur et bordure de WGC, `MinUpdateInterval`, alpha gardé), choix automatique (WGC sur batterie à deux adaptateurs), arrêt quand la source est cachée et nouvel essai toutes les 3 s, bureau HDR vers SDR (DrawMultiply, DrawMultiplyTonemap, « Forcer le SDR ») ; vérifié au pixel près sur l'écran réel par les deux méthodes. Écart : le duplicateur ouvre l'écran sur son propre adaptateur, la règle « écran hors de l'adaptateur de rendu → WGC » ne s'applique donc pas |
| Capture de fenêtre | Fait | `wincap.rs`, `wgc.rs` (`window-capture.c`, `window-helpers.c`, `dc-capture.c`) : fenêtre retrouvée par ses chaînes (`window_rating` : classe, titre, exécutable, classes UWP et génériques, pénalité d'un autre exécutable ; `EnumWindows` sans les fenêtres masquées pour WGC), cherchée chaque seconde, taille vérifiée toutes les 0,2 s, choix automatique (navigateurs et classes Office, UWP, SDL… en WGC), BitBlt de la zone cliente dans le contexte DPI de la fenêtre avec le curseur (`DrawIconEx`), rendu opaque ; WGC sur la zone cliente avec l'alpha de la fenêtre, curseur caché quand un autre processus a le premier plan, libération quand la source est cachée ; vérifié de bout en bout sur une vraie fenêtre d'un autre processus par les deux méthodes. La case « Compatibilité » ne change pas l'image : la copie passe toujours par une section DIB, ce qu'OBS fait dans ce mode. Le son de la fenêtre dépend de la capture audio d'une application (ligne plus bas) |
| Capture de jeu | Partiel | propriétés d'OBS (modes, fenêtres, compatibilité) ; pas d'injection (moteur vidéo) |
| Périphérique de capture vidéo (webcam, carte) | Partiel | énumération DirectShow portée de libdshowcapture (périphériques, capacités, audio) et propriétés complètes ; pas encore d'image |
| Capture audio d'entrée / de sortie | Fait | mesure, filtres, propriétés (choix du périphérique) ; pas de mixage vers une sortie |
| Capture audio d'une application | Partiel | propriétés d'OBS (fenêtre, critères) ; pas de capture |
| Image | Fait | rendue (alpha prémultiplié ou sRGB linéaire), GIF animés (délais, boucles NETSCAPE2.0, redémarrage), rechargement à la modification, déchargement quand cachée |
| Diaporama | Fait | obs-slideshow-mk2 porté : fichiers et dossiers, tampons de 5, minuterie (durée + transition), une fois / boucle / aléatoire, masquer à la fin, comportements à l'activation, mode manuel, coupure / fondu / balayage / glissement, taille et cadrage par aspect, raccourcis Lecture/Pause, Relancer, Arrêter, Diapo suivante / précédente ; testé sur le GPU |
| Couleur | Fait | rendue par le moteur vidéo |
| Texte (GDI+) | Fait | rendu GDI+ (police, contour, dégradé, fond, étendue, vertical, fichier, journal) |
| Source média (FFmpeg) | Fait | `obs-ffmpeg-source.c` et `media-playback` portés (`media.rs`) avec les DLL FFmpeg d'OBS (`MediaReader` d'obs-platform : flux vidéo et audio choisis par `av_find_best_stream`, paquets rangés par flux, conversion RGBA par swscale avec l'espace et la gamme de l'image — ou la gamme imposée « Gamme de couleurs YUV » —, son en flottants plans, `best_effort_timestamp` et `duration` de l'image, recherche `AVSEEK_FLAG_BACKWARD` ou `FRAME`). Un fil par média comme `mp_media_thread` : cadence sur les horodatages (`next_ns`, écart maximal 2 s, sommeil de 200 ms au plus), vitesse 1 à 200 %, boucle, fin (`media_stopped` : image effacée si « Ne rien afficher lorsque la lecture se termine », fermeture si « Fermer le fichier quand cette source est inactive »), pause, arrêt, recherche, image préchargée affichée au démarrage. Source : réglages d'OBS et leurs règles de redémarrage (`ffmpeg_source_update`), activation au programme (« Reprendre depuis le début quand cette source redevient active »), flux réseau (format d'entrée, tampon `buffer_size`, `stimeout`, `nobuffer` sans tampon, options FFmpeg, première image clé attendue, rappel d'interruption, « Disconnected. Reconnecting... » puis reconnexion après le délai réglé), alpha prémultiplié en gamma ou en linéaire comme `obs_source_render_async_video`, raccourcis Relancer, Lecture / Pause (paire), Arrêter, états `obs_media_state`. « Précharger la vidéo en RAM » (`full_decode` d'un fichier local) : tout le média décodé en mémoire à l'ouverture, lecture et recherche (première image à l'horodatage visé, comme `mp_cache`) puisées dans la mémoire. Différence : le décodage reste logiciel même avec « Utiliser le décodage matériel » (même image). Vérifié : fichier encodé puis relu (durée, couleur, 60 images, clés, son, recherche), vraie lecture dans l'application (rouge puis bleu à leur heure, fin, Relancer, Pause par sa touche, Arrêter) |
| Source VLC | Absent | |
| Navigateur | Partiel | propriétés d'OBS modifiables ; pas de moteur navigateur |
| Scène imbriquée, groupe | Fait | rendus récursivement, transitions d'affichage des éléments (et des enfants d'un groupe) |
| Filtres vidéo (chroma key, clé couleur, correction, LUT, rognage, défilement, netteté, masque, mise à l'échelle, délai, HDR) | Fait | `get_defaults` et `get_properties` des 15 filtres vidéo d'obs-filters (`props_filters.rs`, v1 et v2, rappels compris). Rendu sur le GPU (`video_filters.rs`, effets d'obs-filters en WGSL) : chaque filtre actif, dans l'ordre du fichier, reçoit le rendu de sa cible dans une texture vidée (`obs_source_process_filter_begin`) puis le dessine avec son effet ; mélange ONE/INVSRCALPHA ou alpha droit (incrustations v1), lecture sRGB des v2. Réglages traduits comme les `*_update` : rognage relatif ou absolu, défilement (vitesse, boucle WRAP ou bord transparent, remise à zéro à l'affichage), mise à l'échelle (`%dx%d`, `%d:%d`, canevas de base, point/bilinéaire/bicubique/lanczos/aire, lowres sous ×2, aire agrandie, correction d'aspect), correction des couleurs v1 et v2 (matrices contraste, luminosité, saturation, teinte en quaternion, opacité, couleurs multipliée/ajoutée, gamma), incrustations par couleur, chrominance (Cb/Cr, flou en boîte, débordement) et luminance v1/v2 avec les préréglages, netteté, masque/mélange (5 effets, image en alpha droit relue quand le fichier change, GIF animé, proportions gardées), LUT (PNG 512×512 en cube 64³, .cube 1D/3D avec domaine, demi-flottants de libobs, techniques Draw3D/Alpha/Amount/Domain/1D), délai de rendu (images gardées à la fréquence du profil, rien avant la dernière). Espace de couleur suivi comme libobs : « SDR sur HDR » (GammaSrgb ou GammaPower, blanc SDR du profil) passe en 709 étendu (textures 16 bits flottants), les filtres v2 s'y effacent, rognage/défilement/échelle/délai y passent par `DrawTonemap` vers sRGB, « Mappage tonal HDR » (Reinhard, MaxRGB, MaxRGB SDR) s'y applique. Aperçu de la fenêtre Filtres et de Propriétés avec les filtres ; cadre de sélection à la taille filtrée. Filtres asynchrones (vidéo d'une source asynchrone) avec les captures/médias. |
| Filtres NVIDIA (fond, écran vert) | Absent | |

## 11. Streamlabs Desktop (ce que l'utilisateur veut retrouver, en mieux)

| Fonction | Statut | Remarque |
|---|---|---|
| Barre latérale | Fait | |
| Disposition de l'éditeur modifiable | Fait | dispositions + détachement |
| Fenêtre « Passer en direct » (titre, catégorie, plateformes) | Absent | |
| Multistream (plusieurs plateformes en même temps) | Absent | |
| Double sortie horizontale / verticale | Absent | |
| Enregistrement sélectif | Absent | |
| Alertes (boîte d'alertes) | Absent | |
| Widgets : objectifs, liste d'événements, chat à l'écran, compteur, crédits, roue, mur d'emotes | Absent | |
| Thèmes / overlays prêts à l'emploi | Absent | |
| Tableau de bord, mode performance | Absent | |
| Moments forts (highlighter), clips | Absent | |
| Collab Cam | Absent | |
| Mixeur par scène (demandé) | Fait | bouton « lier » sur chaque tranche : la scène au programme retient le volume de la source (rangé dans « private_settings » de la scène, qu'OBS garde sans le lire) ; quand une autre scène passe au programme (clic, raccourci, transition du mode studio), ses sources liées glissent vers leur volume en fondu (courbe du curseur, accélère puis ralentit), sans étape d'annulation ; durée du fondu par scène dans Options du mixeur (par défaut celle de la transition) ; toucher le curseur pendant un fondu l'arrête, et une source liée garde le nouveau volume |

## 12. StreamElements (SE.Live) et multi-chat

| Fonction | Statut | Remarque |
|---|---|---|
| Chat Twitch (lecture) | Fait | sans compte, badges, couleurs, emotes Twitch / 7TV / BTTV / FFZ, modération affichée |
| Envoyer un message dans le chat | Absent | demande la connexion d'un compte |
| Modération (bannir, sourdine, supprimer, mode lent) | Absent | |
| Fil d'activité | Partiel | abonnements, offerts, raids, bits, annonces ; pas les follows ni les dons |
| Follows Twitch | Absent | compte requis (EventSub) |
| Dons (StreamElements, Streamlabs, PayPal) | Absent | |
| Alertes à l'écran | Absent | |
| Overlays et widgets | Absent | |
| Bot de chat (commandes, minuteurs, points de fidélité) | Absent | |
| Demandes de musique (media request) | Absent | |
| Statistiques de la chaîne (viewers, follows) | Absent | |
| Kick | Partiel | lecteur écrit et testé, connexion bloquée (accès temps réel changé) : non proposé |
| YouTube | Absent | |
| TikTok Live | Absent | pas d'API officielle |
| Instagram Live, X | Absent | pas d'accès public au chat en direct |

## 13. Fond (fiabilité, distribution)

| Fonction | Statut | Remarque |
|---|---|---|
| Lecture des collections et profils d'OBS | Fait | au bit près, testée contre le C |
| Écriture des collections et profils | Fait | collections écrites (sauvegarde avant la première écriture) ; profils : nouveau, dupliquer, renommer, supprimer, importer, exporter (`manage.rs`), `basic.ini`, `service.json` et encodeurs écrits par les Paramètres |
| Bascule OBS ↔ ce programme | Fait | mêmes fichiers qu'OBS ; tant qu'OBS est ouvert, un bandeau le dit et « Fermer OBS et continuer ici » ferme sa fenêtre principale comme sa croix (vérifié sur un vrai OBS : une seule fenêtre trouvée, docks flottants épargnés) ; OBS fermé, collection, profil et réglages qu'il a réécrits sont relus ; « Ouvrir dans OBS » (menu Fichier) enregistre et lance OBS sur la même collection, le même profil et la même scène ; `--collection`, `--profile` et `--scene` acceptés comme dans OBS (`switch.rs`) |
| Raccourcis clavier (moteur) | Fait | pas d'interface |
| WebSocket (Stream Deck, Touch Portal) | Fait | serveur obs-websocket 5.7.6, RPC 1 (`ws_server.rs`, `ws_requests.rs`) : sous-protocoles JSON et MsgPack, authentification SHA-256 d'OBS, codes de fermeture et d'état, lots (série temps réel, série par image, parallèle) avec variables, 120 requêtes (scènes, sources, réglages, audio, éléments et transformations, filtres, transitions, collections, profils, projecteurs…), événements d'OBS émis avant la réponse, `InputVolumeMeters` toutes les 50 ms calculé comme le plugin ; `config.json` du plugin lu et écrit au même endroit, options `--websocket_port`, `--websocket_password`, `--websocket_ipv4_only`, `--websocket_debug` ; fenêtre « Paramètres du serveur WebSocket » (menu Outils, textes français du plugin, sessions connectées, expulser, informations de connexion avec QR code) et bulles de la zone de notification ; OBS ouvert sur le même port : démarrage à sa fermeture. Vérifié par un vrai client (tests) et sur le vrai programme. diffusion (`GetStreamStatus`, `ToggleStream`, `StartStream`, `StopStream`) et enregistrement (`GetRecordStatus`, `ToggleRecord`, `StartRecord`, `StopRecord` avec le fichier écrit, pause, reprise, fractionnement) et tampon de relecture (`GetReplayBufferStatus`, `ToggleReplayBuffer`, `StartReplayBuffer`, `StopReplayBuffer`, `SaveReplayBuffer`, `GetLastReplayBufferReplay`) et caméra virtuelle (`GetVirtualCamStatus`, `ToggleVirtualCam`, `StartVirtualCam`, `StopVirtualCam` ; « VirtualCam is not available. » sans le filtre d'OBS) pilotent les vraies sorties avec les codes d'état d'obs-websocket ; événements des sorties aux mêmes moments qu'OBS : `StreamStateChanged` (démarrage, en direct, reconnexion, reconnectée, arrêt), `RecordStateChanged` (avec `outputPath` au démarrage et à l'arrêt, pause, reprise), `RecordFileChanged` au fractionnement, `ReplayBufferStateChanged`, `ReplayBufferSaved`, `VirtualcamStateChanged` ; entrées média (`GetMediaInputStatus`, `SetMediaInputCursor`, `OffsetMediaInputCursor`, `TriggerMediaInputAction` avec les codes d'obs-websocket) et leurs événements `MediaInputPlaybackStarted`, `MediaInputPlaybackEnded`, `MediaInputActionTriggered` (diaporamas compris) |
| Scripts Lua / Python | Absent | |
| Plugins natifs | Absent | recensés, jamais exécutés |
| Installateur, mises à jour | Absent | |
| Journaux, rapports de plantage | Fait | `journal.rs` : un journal par lancement (`%APPDATA%\obs-rs-studio\logs`, noms et lignes d'OBS, répétitions résumées, `MaxLogs`), en-tête système, `LogScenes` et messages « User … » d'OBS ; rapports « Crash … » pour les paniques et les exceptions natives (`obs-platform/crash.rs`, module et décalage de l'adresse) avec la question d'OBS (copier le rapport) |
| macOS, Linux | Absent | Windows seulement |
| Tests d'interface (la fenêtre pilotée au clic, au glisser, au clavier) | Fait | egui_kittest, collection de test, fichier relu |

## 14. Motion design

Demandé le 5 décembre 2026 : animer toute l'interface. Référence : les
transitions de Qt dans OBS (presque aucune) et celles de Streamlabs
(survols, menus, panneaux) ; le but est de faire mieux que les deux, sans
ralentir (60 images/s, aucune animation qui retarde une action).

| Fonction | Statut | Remarque |
|---|---|---|
| Barre latérale qui s'ouvre et se ferme en glissant | Fait | 0,3 s |
| Survol des lignes, boutons et icônes en fondu | Fait | lignes, indicateurs, boutons-icônes (appui compris), barre latérale |
| Sélection d'une ligne qui glisse d'une ligne à l'autre | Fait | listes Scènes et Sources : un seul surlignage qui glisse vers la ligne choisie en 0,18 s (reprise en route sans saut), apparaît et s'efface en fondu ; repère de page de la barre latérale qui grandit |
| Menus et listes déroulantes qui s'ouvrent en fondu et en glissé | Fait | toute zone flottante qui apparaît (menus, sous-menus, listes, menus contextuels, boîtes) descend de 8 points en 0,22 s avec sortie cubique, en plus du fondu d'egui (transformation de couche, la souris suit) |
| Fenêtres (Filtres, Propriétés, confirmation) qui apparaissent en fondu | Fait | fenêtres internes (Filtres, Propriétés, Transformer, confirmations) en fondu et glissé ; fenêtres séparées (Propriétés audio avancées, docks détachés) : contenu en fondu à chaque ouverture |
| Changement de page (Éditeur, Statistiques, Réglages) en fondu | Fait | 0,22 s, sortie en douceur |
| Ajout, suppression et déplacement d'une ligne animés dans les listes | Fait | Scènes et Sources (filtres et contenu des groupes compris) : chaque ligne glisse de sa position dessinée vers la nouvelle (ajout, suppression, déplacement, groupe replié), une ligne nouvelle entre en glissé et en fondu ; seule l'image bouge, les zones cliquables restent en place |
| Glisser-déposer des lignes avec aperçu de la place | Fait | fantôme soulevé qui suit le pointeur, barre d'insertion qui glisse, défilement automatique près des bords |
| Poignées de l'aperçu qui grossissent au survol, curseurs adaptés | Fait | redimensionner, tourner, déplacer |
| Blocs : survol des bords, aperçu de l'endroit où un bloc va se poser | Fait | aperçu d'egui_dock animé (`animate_drop_preview`) : il apparaît en fondu en grandissant depuis 92 %, glisse d'une zone à l'autre au lieu de sauter, et s'efface sur place après le dépôt ; aux couleurs du thème ; le réglage « réduire les animations » le rend immédiat. Test `apercu_de_depot_anime` |
| Vumètres : montée et retombée fluides | Fait | décroissance d'OBS, crête maintenue |
| Faders : poignée qui suit la souris en douceur, molette animée | Fait | le volume change aussitôt, la poignée dessinée le rejoint en 0,15 s (clic, molette, fondus de scène) et en 0,05 s au glisser ; elle grossit un peu au survol |
| Nouveaux messages du chat qui glissent en place | Fait | chaque message arrivé pendant la session glisse de 14 points depuis la gauche en fondu (0,22 s) |
| Nouvel événement de l'activité mis en valeur | Fait | il glisse en place, puis garde 4 s un fond et un repère à gauche de la couleur de sa famille qui s'éteignent ; fixe si les animations sont réduites |
| Barre d'état : changement d'état (enregistrement, erreurs) en fondu | Fait | « Enregistrement… », « Enregistrée », erreurs et notifications : le nouveau texte monte en fondu, l'ancien s'efface |
| Indicateur « en direct » / « enregistrement » animé | Fait | point rouge qui pulse pendant l'enregistrement (fixe en pause) ; icône de diffusion rouge qui pulse en direct, grise pendant la connexion ou une coupure ; fixes avec « réduire les animations » |
| Transitions de scène animées dans l'aperçu | Fait | transitions rendues au programme et dans les propriétés |
| Réglage « réduire les animations » (accessibilité) | Fait | Paramètres > Accessibilité > Animations : fondus, glissés, apparitions, barre de navigation et animations d'egui deviennent instantanés ; rangé dans `%APPDATA%\obs-rs-studio\interface.json` (OBS n'a pas ce réglage) |

## Totaux

Comptés ligne par ligne à partir des tableaux ci-dessus :

| Domaine | Fait | Partiel | Absent | Total |
|---|---|---|---|---|
| 1. Fenêtre principale et menus | 26 | 2 | 3 | 31 |
| 2. Bloc Scènes | 10 | 0 | 0 | 10 |
| 3. Bloc Sources | 15 | 1 | 1 | 17 |
| 4. Aperçu et éditeur | 15 | 0 | 1 | 16 |
| 5. Audio | 13 | 1 | 3 | 17 |
| 6. Transitions | 5 | 0 | 0 | 5 |
| 7. Commandes et sorties | 7 | 2 | 1 | 10 |
| 8. Paramètres | 10 | 0 | 0 | 10 |
| 9. Fenêtres et dialogues d'OBS | 12 | 0 | 5 | 17 |
| 10. Types de sources (plugins Windows d'OBS) | 10 | 4 | 2 | 16 |
| 11. Streamlabs Desktop (ce que l'utilisateur veut retrouver, en mieux) | 3 | 0 | 10 | 13 |
| 12. StreamElements (SE.Live) et multi-chat | 1 | 2 | 12 | 15 |
| 13. Fond (fiabilité, distribution) | 7 | 0 | 4 | 11 |
| 14. Motion design | 18 | 0 | 0 | 18 |
| **Ensemble** | **152** | **12** | **42** | **206** |

Sur 206 fonctions : 152 faites (74 %), 12 partielles (6 %), 42 absentes (20 %).

## Ordre de travail

Les lots qui débloquent le plus de lignes d'abord :

1. **Modifier et enregistrer** : écrire la collection et le profil (le moteur
   sait déjà le faire au bit près), puis ajouter / supprimer / renommer /
   réordonner scènes et sources, œil et verrou, volumes, Propriétés d'une
   source, Transformer, déplacer à la souris, menus Édition et Collection,
   pages de Paramètres modifiables. Débloque une grande partie des sections
   1, 2, 3, 4, 5, 8 et 9.
2. **Moteur vidéo** (`wgpu`) : rendu des scènes, captures d'écran, de fenêtre,
   de jeu et webcam, texte, média, navigateur, filtres vidéo, transitions,
   canevas vertical, projecteurs, multivue. Sections 4, 6, 10.
3. **Sorties** : encodeurs matériels et x264, enregistrement, diffusion
   RTMP / SRT / WHIP, relecture, caméra virtuelle, statistiques de diffusion.
   Section 7, et la fenêtre « Passer en direct » de Streamlabs.
4. **Mixeur par scène avec fondu**, écoute, pistes, chaîne latérale,
   rééchantillonnage. Section 5.
5. **Comptes et diffusion** : connexion Twitch (follows, envoi dans le chat,
   modération, titre et catégorie), alertes, widgets, bot, puis YouTube et
   les autres plateformes. Sections 11 et 12.
6. **Le reste** : WebSocket, scripts, journaux, installateur, thèmes,
   traductions. Sections 1 et 13.

Ce fichier est tenu à jour à chaque lot : une ligne passe à **Fait** quand
elle est vérifiée dans la fenêtre (capture) et par les tests.
