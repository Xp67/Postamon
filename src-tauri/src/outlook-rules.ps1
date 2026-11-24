# Legge le regole di Outlook classico per importarle in Postamon. Sola
# lettura: in Outlook non cambia niente.
#
# Scrive il risultato in JSON (UTF-8) nel file -Out: per ogni casella le sue
# regole, con condizioni, eccezioni e azioni attive, e in closePid il processo
# di Outlook da richiudere se l'ha avviato questo script (lo chiude Postamon
# con Restart Manager, come per la rubrica).
#
# Uscita 3: Outlook classico non è installato.
param([Parameter(Mandatory = $true)] [string]$Out)
$ErrorActionPreference = 'Stop'

$wasOpen = @(Get-Process OUTLOOK -ErrorAction SilentlyContinue).Count -gt 0
try {
  $ol = New-Object -ComObject Outlook.Application
} catch {
  exit 3
}

function Text($value) {
  if ($null -eq $value) { return '' }
  return ([string]$value).Trim()
}

# Indirizzo SMTP: le voci Exchange ('EX') hanno un indirizzo interno da risolvere.
function Smtp($recipient) {
  $address = Text $recipient.Address
  if ($address -match '@') { return $address }
  try {
    return Text $recipient.AddressEntry.GetExchangeUser().PrimarySmtpAddress
  } catch {
    return ''
  }
}

$conditionNames = 'Account', 'AnyCategory', 'Body', 'BodyOrSubject', 'CC', 'Category', 'FormName', 'From',
  'FromAnyRSSFeed', 'FromRssFeed', 'HasAttachment', 'Importance', 'MeetingInviteOrUpdate', 'MessageHeader',
  'NotTo', 'OnLocalMachine', 'OnlyToMe', 'OnOtherMachine', 'RecipientAddress', 'SenderAddress',
  'SenderInAddressList', 'SentTo', 'Sensitivity', 'Subject', 'ToMe', 'ToOrCc'
$actionNames = 'AssignToCategory', 'ClearCategories', 'CopyToFolder', 'Delete', 'DeletePermanently',
  'DesktopAlert', 'Forward', 'ForwardAsAttachment', 'MarkAsTask', 'MoveToFolder', 'NewItemAlert',
  'NotifyDelivery', 'NotifyRead', 'PlaySound', 'Redirect', 'Stop'

function Read-Conditions($set) {
  $list = @()
  foreach ($name in $conditionNames) {
    try {
      $c = $set.$name
      if ($null -eq $c -or -not $c.Enabled) { continue }
      $texts = @()
      $addresses = @()
      try { if ($null -ne $c.Text) { $texts += @($c.Text | ForEach-Object { Text $_ } | Where-Object { $_ }) } } catch { }
      try { if ($null -ne $c.Address) { $texts += @($c.Address | ForEach-Object { Text $_ } | Where-Object { $_ }) } } catch { }
      try {
        if ($null -ne $c.Recipients) {
          foreach ($r in $c.Recipients) { $a = Smtp $r; if ($a) { $addresses += $a } }
        }
      } catch { }
      $list += [ordered]@{ kind = $name; texts = $texts; addresses = $addresses }
    } catch { }
  }
  return $list
}

function Read-Actions($set) {
  $list = @()
  foreach ($name in $actionNames) {
    try {
      $a = $set.$name
      if ($null -eq $a -or -not $a.Enabled) { continue }
      $folder = ''
      $addresses = @()
      try { if ($null -ne $a.Folder) { $folder = Text $a.Folder.FolderPath } } catch { }
      try {
        if ($null -ne $a.Recipients) {
          foreach ($r in $a.Recipients) { $x = Smtp $r; if ($x) { $addresses += $x } }
        }
      } catch { }
      $list += [ordered]@{ kind = $name; folder = $folder; addresses = $addresses }
    } catch { }
  }
  return $list
}

$stores = New-Object System.Collections.ArrayList
$result = [ordered]@{ stores = @(); closePid = 0; error = '' }
try {
  foreach ($store in $ol.GetNamespace('MAPI').Stores) {
    try { $rules = $store.GetRules() } catch { continue }
    $list = @()
    foreach ($r in $rules) {
      try {
        $list += [ordered]@{
          name       = Text $r.Name
          enabled    = [bool]$r.Enabled
          order      = [int]$r.ExecutionOrder
          send       = ($r.RuleType -eq 1)
          conditions = @(Read-Conditions $r.Conditions)
          exceptions = @(Read-Conditions $r.Exceptions)
          actions    = @(Read-Actions $r.Actions)
        }
      } catch { }
    }
    if ($list.Count -gt 0) { [void]$stores.Add([ordered]@{ store = Text $store.DisplayName; rules = $list }) }
  }
  $result.stores = $stores.ToArray()
} catch {
  $result.error = $_.Exception.Message
}
# Outlook avviato da qui e ancora senza finestre: va richiuso.
try {
  if (-not $wasOpen -and $ol.Explorers.Count -eq 0 -and $ol.Inspectors.Count -eq 0) {
    $p = Get-Process OUTLOOK -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($p) { $result.closePid = $p.Id }
  }
} catch { }
$json = ConvertTo-Json -InputObject $result -Depth 8 -Compress
[IO.File]::WriteAllText($Out, $json, (New-Object System.Text.UTF8Encoding $false))
