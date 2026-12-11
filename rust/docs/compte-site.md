# Connexion du logiciel au site

Ce document s'adresse à l'équipe qui construit le site, avec son tableau de bord. Il dit ce que le site doit offrir pour qu'obs-rs-studio s'y connecte.

Le modèle est celui de StreamElements :
- la personne lie ses chaînes (TikTok, Kick, YouTube, Twitch) sur le site ;
- le logiciel se connecte une fois au compte du site ;
- le logiciel ne voit jamais les mots de passe ni les jetons des plateformes.

Le logiciel ne parle qu'au site. Le site garde les liaisons aux plateformes et en tire ce dont le logiciel a besoin.

Côté logiciel, tout ce qui suit est écrit dans `crates/obs-app/src/account.rs`. Un site d'essai local le vérifie : voir `FakeSite` dans les essais de ce fichier.

## Adresse et transport

- Adresse de base : `https://votre-site` (saisie dans le logiciel, ou fixée à la compilation par la variable `OBS_RS_SITE` : le champ d'adresse disparaît alors).
- `https` est obligatoire. `http` n'est accepté que vers la machine elle-même (`127.0.0.1`, `localhost`, `[::1]`), pour les essais.
- Corps des requêtes `POST` : `application/x-www-form-urlencoded`. Réponses : JSON.

## 1. Connexion dans le navigateur (OAuth 2, RFC 8252 et PKCE)

C'est la connexion proposée en premier, dès la première ouverture du logiciel. Le code d'appareil (section 1 bis) reste proposé à côté.

Dans les deux cas, le logiciel est un client public :
- `client_id=obs-rs-studio` ;
- pas de secret ;
- droits demandés : `scope=profile platforms chat events stream`.

### Ouverture de la page

Le logiciel ouvre dans le navigateur `GET /oauth/authorize` avec :

| Paramètre | Valeur |
|---|---|
| `response_type` | `code` |
| `client_id` | `obs-rs-studio` |
| `redirect_uri` | `http://127.0.0.1:{port}/retour` |
| `scope` | les droits ci-dessus |
| `state` | valeur au hasard, à rendre telle quelle |
| `code_challenge` | empreinte SHA-256 du secret, en base64url sans `=` |
| `code_challenge_method` | `S256` |
| `provider` | facultatif : `twitch`, `youtube`, `kick` ou `tiktok` |

- Le **port change à chaque connexion**. Le site doit accepter n'importe quel port pour `127.0.0.1`, et rien d'autre que le chemin `/retour` (RFC 8252, section 7.3).
- `provider` est présent quand la personne a cliqué « Continuer avec Twitch », par exemple. Le site la mène alors directement à cette plateforme. Sans `provider`, il montre sa page de connexion.
- Le secret ne quitte pas le logiciel avant l'échange. Le site doit refuser une demande sans `code_challenge`.

### Retour au logiciel

Le site redirige vers `redirect_uri` :
- accepté : `?code=…&state=…` ;
- refusé : `?error=access_denied&state=…` (`error_description` est affiché pour les autres erreurs).

Le logiciel ignore un retour dont le `state` n'est pas le sien. Il attend dix minutes au plus.

### Échange du code

`POST /oauth/token`, avec `grant_type=authorization_code`, `code`, `redirect_uri` (le même), `client_id` et `code_verifier`.

Le code ne sert qu'une fois. La réponse 200 est celle de la section 1.2.

## 1 bis. Connexion par code d'appareil (OAuth 2, RFC 8628)

Pour se connecter depuis un téléphone ou un autre ordinateur.

### 1.1 Demande de code

`POST /oauth/device_authorization`, avec `client_id` et `scope`.

Réponse 200 :

```json
{
  "device_code": "…",
  "user_code": "WDJB-MJHT",
  "verification_uri": "https://votre-site/activer",
  "verification_uri_complete": "https://votre-site/activer?code=WDJB-MJHT",
  "expires_in": 600,
  "interval": 5
}
```

Le logiciel affiche `user_code`. Le bouton « Ouvrir la page » ouvre `verification_uri_complete` s'il existe, sinon `verification_uri`. Sur cette page, la personne se connecte au site (si besoin), vérifie le code et accepte.

### 1.2 Attente des jetons

Le logiciel envoie `POST /oauth/token` toutes les `interval` secondes, avec :
- `grant_type=urn:ietf:params:oauth:grant-type:device_code` ;
- `device_code` ;
- `client_id`.

Réponses :

| Cas | Statut | Corps |
|---|---|---|
| Accepté | 200 | `{"access_token", "refresh_token", "token_type": "Bearer", "expires_in"}` |
| Pas encore accepté | 400 | `{"error": "authorization_pending"}` |
| Trop rapide | 400 | `{"error": "slow_down"}` : le logiciel ajoute 5 s à l'intervalle |
| Refusé | 400 | `{"error": "access_denied"}` |
| Code expiré | 400 | `{"error": "expired_token"}` |

Pour toute autre erreur, le logiciel affiche `error_description`, sinon `error`.

### 1.3 Rafraîchissement

`POST /oauth/token`, avec `grant_type=refresh_token`, `refresh_token` et `client_id`.

- Réponse 200 : comme ci-dessus. `refresh_token` peut manquer, et le logiciel garde alors l'ancien.
- Réponse `{"error": "invalid_grant"}` (ou 401) : le logiciel se déconnecte localement et le dit.

Le logiciel rafraîchit dans deux cas : quand le jeton d'accès expire dans moins de 30 s, et quand une requête répond 401 (une seule fois).

### 1.4 Déconnexion

`POST /oauth/revoke` (RFC 7009), avec `token` et `client_id`. Le logiciel l'envoie pour le jeton d'accès, puis pour le jeton de rafraîchissement, et n'attend pas la réponse.

## 2. Profil

`GET /api/v1/me`, avec l'en-tête `Authorization: Bearer <access_token>`.

```json
{
  "id": "u1",
  "name": "Kisiloff",
  "platforms": [
    {"platform": "tiktok", "login": "moi", "display_name": "Moi"},
    {"platform": "twitch", "login": "moi_tv", "display_name": ""}
  ]
}
```

- `platform` vaut `tiktok`, `kick`, `youtube` ou `twitch`.
- 401 : jeton refusé.

La page Compte du logiciel affiche le nom et les chaînes liées. Son bouton « Gérer sur le site » ouvre l'adresse de base.

## 3. Infos du direct (fenêtre « Passer en direct »)

Avant chaque direct, le logiciel montre le titre et la catégorie de chaque chaîne liée, et les change si la personne les modifie. Tous ces appels portent l'en-tête `Authorization: Bearer <access_token>` ; un 401 déclenche un rafraîchissement puis un seul nouvel essai.

### 3.1 Lecture

`GET /api/v1/channels`

```json
{
  "channels": [
    {"platform": "twitch", "title": "Soirée Minecraft", "category": {"id": "27471", "name": "Minecraft"}},
    {"platform": "tiktok", "title": "", "category": null}
  ]
}
```

Une entrée par chaîne liée qui a un titre ou une catégorie. `category` peut manquer ou valoir `null`.

### 3.2 Recherche de catégorie

`GET /api/v1/categories?platform=twitch&query=mine`

```json
{"categories": [{"id": "27471", "name": "Minecraft"}]}
```

Le logiciel envoie la recherche 300 ms après la dernière frappe, une à la fois. `id` est celui que la plateforme attend (`game_id` de Twitch, par exemple).

### 3.3 Mise à jour

`POST /api/v1/channels/{platform}`, corps `application/x-www-form-urlencoded` :
- `title` ;
- `category_id`, absent si aucune catégorie n'est choisie.

Réponse 200 ou 204 si la plateforme a accepté. Sinon, un statut d'erreur avec `{"error", "error_description"}` : le logiciel affiche `error_description` sous la chaîne concernée et propose de passer en direct quand même. Il n'envoie que les chaînes modifiées.

## 4. Chat : écrire et modérer

Le logiciel n'agit que sur les chaînes de la personne, celles de `/api/v1/me`. `{platform}` vaut `twitch`, `youtube`, `kick` ou `tiktok`. Les corps sont en `application/x-www-form-urlencoded`.

| Requête | Champs | Effet |
|---|---|---|
| `POST /api/v1/chat/{platform}/messages` | `message` | envoie un message |
| `DELETE /api/v1/chat/{platform}/messages/{id}` | | supprime un message |
| `POST /api/v1/chat/{platform}/bans` | `user_id`, `duration` en secondes (absent : définitif) | sourdine ou bannissement |
| `DELETE /api/v1/chat/{platform}/bans/{user_id}` | | lève la sanction |
| `POST /api/v1/chat/{platform}/settings` | un seul : `slow` (secondes, 0 : coupé), `followers_only`, `subs_only` ou `emotes_only` (1 ou 0) | change un mode du chat |
| `POST /api/v1/chat/{platform}/clear` | | vide le chat |

Réponse 200 ou 204 si la plateforme a accepté. Sinon, un statut d'erreur avec `{"error", "error_description"}` : le logiciel affiche `error_description` dans le bloc Chat. Une plateforme qui n'a pas la fonction répond de la même façon (par exemple `{"error": "unsupported", "error_description": "TikTok n'a pas de mode lent"}`).

Les requêtes partent une à une, dans l'ordre. Le bot de chat envoie ses réponses par la première.

## 5. Diffusions YouTube

Quand le profil diffuse vers YouTube et que le compte a une chaîne `youtube`, le bouton « Gérer la diffusion » ouvre une fenêtre comme celle d'OBS. Le logiciel ne parle qu'au site, et le site appelle l'API YouTube Live avec le jeton qu'il garde.

| Requête | Réponse ou effet |
|---|---|
| `GET /api/v1/youtube` | `{"channel": {"id", "title"}, "categories": [{"id", "name"}]}` |
| `GET /api/v1/youtube/broadcasts` | `{"broadcasts": [...]}` : les diffusions prêtes ou en cours, comme ci-dessous |
| `POST /api/v1/youtube/broadcasts` | crée une diffusion, champs ci-dessous ; rend `{"id", "stream_id", "server", "key"}` |
| `POST /api/v1/youtube/broadcasts/{id}/select` | relie une diffusion existante à une clé de stream ; même réponse |
| `POST /api/v1/youtube/broadcasts/{id}/thumbnail` | reçoit l'image dans le corps (`Content-Type` : `image/png`, `image/jpeg` ou `image/gif`, 2 Mio au plus) |
| `POST /api/v1/youtube/broadcasts/{id}/start` | passe la diffusion en direct |
| `POST /api/v1/youtube/broadcasts/{id}/stop` | termine la diffusion |
| `GET /api/v1/youtube/streams/{stream_id}` | `{"status"}`, le `streamStatus` de YouTube (`active` quand YouTube reçoit le flux) ; demandé toutes les secondes avant un démarrage manuel |

Une diffusion de la liste : `{"id", "title", "status", "scheduled_start", "auto_start", "auto_stop"}`, où `status` est le `lifeCycleStatus` de YouTube et `scheduled_start` une date RFC 3339 (absente si la diffusion vient de YouTube Studio).

Les champs de la création, en `application/x-www-form-urlencoded` :

| Champ | Valeur |
|---|---|
| `title`, `description` | textes |
| `privacy` | `public`, `unlisted` ou `private` |
| `category_id` | identifiant d'une catégorie de `/api/v1/youtube` |
| `made_for_kids`, `auto_start`, `auto_stop`, `dvr` | `1` ou `0` |
| `latency` | `normal`, `low` ou `ultraLow` |
| `projection` | `rectangular` ou `360` |
| `scheduled_start` | date RFC 3339 |
| `bind` | `1` : créer aussi la clé de stream ; `0` : diffusion seulement planifiée, `stream_id`, `server` et `key` peuvent être absents |

Le logiciel explique lui-même ces valeurs de `error` : `liveStreamingNotEnabled`, `livePermissionBlocked`, `errorExecutingTransition`, `errorStreamInactive`, `invalidTransition`. Pour les autres, il affiche `error_description`.

## 6. À venir (pas encore dans le logiciel)

Les points suivants sont prévus. Ils seront écrits quand le site pourra les servir :

- **Événements en direct** : un WebSocket `wss://votre-site/api/v1/events`, avec le même en-tête `Authorization`. Il enverrait un message JSON par événement, toutes plateformes confondues :
  - les messages du chat ;
  - les follows, abonnements, dons, cadeaux TikTok, raids ;
  - les suppressions de messages.

  Le logiciel les afficherait dans ses blocs Chat et Activité.
- **Clé de stream** : `GET /api/v1/stream?platform=twitch`, qui rendrait `{"server", "key"}`. Elle remplirait Paramètres > Stream, comme le fait OBS quand un compte est lié.

## Ce que le logiciel garde

Le fichier est `%APPDATA%\obs-rs-studio\compte.json` :
- l'adresse du site, en clair ;
- les jetons, chiffrés avec DPAPI pour la session Windows de la personne, en base64.

Les jetons n'apparaissent dans aucun journal.
