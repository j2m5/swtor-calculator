# Sourced by alfe-smoke-windows.ps1; every mutation below uses normal desktop input.
# UIA supplies visible label bounds only; it never invokes a button or application callback.
if (-not ('SwtorChoicePixels' -as [type])) {
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
public static class SwtorChoicePixels {
    public static Rectangle[] Find(int left, int top, int width, int height, int color) {
        using (var bitmap = new Bitmap(width,height)) {
            using (var graphics = Graphics.FromImage(bitmap)) graphics.CopyFromScreen(left,top,0,0,bitmap.Size);
            var seen = new bool[width*height]; var boxes = new List<Rectangle>();
            for(int y=0;y<height;y++) for(int x=0;x<width;x++) {
                int start=y*width+x;
                if(seen[start] || (bitmap.GetPixel(x,y).ToArgb()&0xffffff)!=color) continue;
                var queue=new Queue<int>(); queue.Enqueue(start); seen[start]=true;
                int minX=x,maxX=x,minY=y,maxY=y,count=0;
                while(queue.Count>0) {
                    int p=queue.Dequeue(),px=p%width,py=p/width; count++;
                    minX=Math.Min(minX,px);maxX=Math.Max(maxX,px);minY=Math.Min(minY,py);maxY=Math.Max(maxY,py);
                    foreach(int n in new[]{px>0?p-1:-1,px+1<width?p+1:-1,py>0?p-width:-1,py+1<height?p+width:-1}) {
                        if(n<0 || seen[n]) continue;
                        seen[n]=true;
                        if((bitmap.GetPixel(n%width,n/width).ToArgb()&0xffffff)==color) queue.Enqueue(n);
                    }
                }
                if(count>300 && maxX-minX>45 && maxY-minY>20) boxes.Add(new Rectangle(left+minX,top+minY,maxX-minX+1,maxY-minY+1));
            }
            return boxes.ToArray();
        }
    }
}
'@
}
function Get-ActiveBuildQuestion {
    $state = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object choices_active).Count -eq 1 } 'latest build question'
    Show-EndOfReply $state
    return Read-AlfeInspection
}
function Get-ChoiceRegion([string]$Label, [bool]$Enabled = $true) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, $Label)
    $found = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
    $matches = @($found | Where-Object {
        $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and
        $_.Current.IsEnabled -eq $Enabled -and -not $_.Current.IsOffscreen -and
        $_.Current.BoundingRectangle.Width -gt 0
    })
    $origin = New-Object 'SwtorMeasureWindow+Point'
    if (-not [SwtorMeasureWindow]::ClientToScreen($window,[ref]$origin)) { throw 'Cannot map accessible choice to native client.' }
    if ($matches.Count -eq 1) { $rect = $matches[0].Current.BoundingRectangle }
    else {
        # Some Slint Windows backends omit UIA. Locate actual painted chip regions,
        # then select by the visible question's public label order, never action IDs.
        [SwtorMeasureWindow]::Move($window,20,720)
        Start-Sleep -Milliseconds 100
        $color = if ($Enabled) { 0x183641 } else { 0x14242e }
        $regions = @([SwtorChoicePixels]::Find($origin.x + [int](440*$ScaleFactor),$origin.y + [int](160*$ScaleFactor),[int](910*$ScaleFactor),[int](390*$ScaleFactor),$color) | Sort-Object Y,X)
        $state = Read-AlfeInspection
        $questions = @($state.pages.alfe.messages | Where-Object { $_.choices_active -eq $Enabled -and @($_.options) -ccontains $Label })
        if ($questions.Count -ne 1) { throw "Cannot identify unique visible question for '$Label'." }
        $labels = @($questions[0].options)
        if ($regions.Count -ne $labels.Count) { throw "Visible chip count for '$Label' is $($regions.Count); expected $($labels.Count)." }
        $index = [Array]::IndexOf($labels,$Label)
        $rect = $regions[$index]
    }
    $x = ($rect.X + $rect.Width / 2 - $origin.x) / $ScaleFactor
    $y = ($rect.Y + $rect.Height / 2 - $origin.y) / $ScaleFactor
    if ($x -lt 440 -or $x -gt 1360 -or $y -lt 160 -or $y -gt 550) { throw "Choice '$Label' is outside the visible conversation: $x,$y." }
    return @($x,$y)
}
function Click-BuildChoice([string]$Label) {
    $before = Get-ActiveBuildQuestion
    $question = @($before.pages.alfe.messages | Where-Object choices_active)[0]
    if (@($question.options) -cnotcontains $Label) { throw "Latest question does not offer '$Label': $($question.options -join ', ')" }
    $point = Get-ChoiceRegion $Label
    Invoke-PointerClick $window $point[0] $point[1]
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object { $_.id -eq $question.id -and $_.choices_active }).Count -eq 0 } "pointer choice $Label"
    return Read-AlfeInspection
}
function Assert-BuildGearUnchanged($Expected, $Actual, [string]$Phase) {
    Assert-AlfeCharacter $Expected $Actual $Phase
    if ((ConvertTo-Json -Compress @($Expected.pages.alfe.displayed_equipment)) -cne (ConvertTo-Json -Compress @($Actual.pages.alfe.displayed_equipment))) { throw "Installed modifications changed during $Phase" }
}
function Assert-WatchmanComparison([string]$Answer) {
    # Each comparison strategy must carry independently inspectable numbers.
    $rows = @($Answer -split "`n" | Where-Object { $_ -match '2916' -and $_ -match '\+194' -and $_ -match '6238' })
    if ($rows.Count -ne 2) { throw "Both Watchman comparison rows must show 2916 accuracy, +194 reserve and 6238 critical; found $($rows.Count)." }
}
function Invoke-BuildChoicesAcceptance {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    # Independent clean profile, even when running after the original lifecycle cases.
    Stop-LaunchedTree $process
    $process.Dispose()
    $script:dataDirectory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-alfe-choices-' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($dataDirectory)
    Start-AlfeSession
    $baseline = Read-AlfeInspection
    Invoke-PointerClick $window 145 705
    $null = Wait-Alfe { param($s) $s.pages.alfe.opened } 'open independent build chat'
    $callsBefore = @((Get-FixtureState).requests).Count
    $null = Set-AlfeDraft 'Собери Watchman'
    Invoke-PointerClick $window 1266 610
    $question = Get-ActiveBuildQuestion
    $script:snapshots.build_choices_initial = $question
    Assert-BuildGearUnchanged $baseline $question 'unanswered augment question'
    $augments = @($question.pages.alfe.messages | Where-Object choices_active)[0]
    if (@($augments.options) -cnotcontains '296 (83)') { throw 'Missing rating-296 Augment 83 choice.' }
    $null = Click-BuildChoice 'Другие рейтинги'
    $more = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $baseline $more 'augment rating pagination'
    $remaining = @($more.pages.alfe.messages | Where-Object choices_active)[0]
    if (@($remaining.options) -cnotcontains 'Без аугов') { throw 'Missing option to build without augments.' }
    $null = Click-BuildChoice '318 (86)'
    $gcd = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $baseline $gcd 'augment choice'
    $gcdOptions = @($gcd.pages.alfe.messages | Where-Object choices_active)[0].options
    foreach ($option in @('1,4 с', '1,3 с', '1,3 с + Zeal')) {
        if (@($gcdOptions) -cnotcontains $option) { throw "Missing GCD choice $option." }
    }
    # Restart while a question is pending; normal history selection restores its tags.
    $chatId = $gcd.pages.alfe.selected_id
    Stop-LaunchedTree $process
    $process.Dispose()
    Start-AlfeSession
    Invoke-PointerClick $window 145 705
    $history = Wait-Alfe { param($s) $s.pages.alfe.opened -and @($s.pages.alfe.chats).Count -eq 1 } 'pending build history after restart'
    if ($history.pages.alfe.selected_id -ne $chatId) { Invoke-PointerClick $window 250 282 }
    $restored = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $baseline $restored 'pending build after restart'
    $null = Click-BuildChoice '1,4 с'
    $null = Click-BuildChoice 'Fortune на крит'
    $null = Click-BuildChoice 'Красный стим'
    $reserve = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $baseline $reserve 'stim choice'
    $null = Click-BuildChoice 'Запас +150–200'
    $helmet = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $baseline $helmet 'Entity mask question'
    $null = Click-BuildChoice 'Под рейдовую маску'
    $comparison = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $baseline $comparison 'strategy comparison'
    Assert-WatchmanComparison (Read-StoredAnswer $chatId)
    $script:snapshots.build_choices_comparison = $comparison
    Save-AlfeCase 'build-choices-comparison'
    # Scroll to the old first question and physically click its disabled label.
    Invoke-PointerClick $window 1363 163
    $old = Get-ChoiceRegion '296 (83)' $false
    $beforeStale = Read-AlfeInspection
    Invoke-PointerClick $window $old[0] $old[1]
    $afterStale = Read-AlfeInspection
    if ((ConvertTo-Json -Compress @($beforeStale.pages.alfe.messages) -Depth 7) -cne (ConvertTo-Json -Compress @($afterStale.pages.alfe.messages) -Depth 7)) { throw 'Clicking a historical build choice changed the dialogue.' }
    Assert-BuildGearUnchanged $baseline $afterStale 'historical choice click'
    $applied = Click-BuildChoice 'Баланс'
    $applied = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.gear_catalog_ids | Where-Object { $_ -ge 0 }).Count -eq 14 } 'final strategy equips Watchman'
    if ($applied.accuracy -ne 2916) { throw "Watchman equipped accuracy is $($applied.accuracy), expected 2916." }
    $answer = Read-StoredAnswer $chatId
    if ($answer -notmatch '2376' -or $answer -notmatch '\+194') { throw 'Final Watchman receipt must show 2376 alacrity and +194 reserve.' }
    $tier318 = @($bundledCatalog | Where-Object { $_.category -eq 'augment' -and $_.rating -eq 318 } | ForEach-Object name)
    $details = @($applied.pages.alfe.displayed_equipment)
    if ($details.Count -ne 14) { throw 'Expected fourteen equipped Watchman slots.' }
    foreach ($piece in $details) {
        $augment = [regex]::Match($piece.detail,'(?m)^Augment: (.+)\r?$').Groups[1].Value.Trim()
        if ($tier318 -cnotcontains $augment) { throw "Missing installed rating-318 augment in $($piece.name): $augment" }
    }
    # These are the rendered, combined installed-item tooltips from the active GUI
    # character, independently of the assistant's forecast or receipt.
    foreach ($rating in @(@('Accuracy Rating',2916), @('Alacrity Rating',2376), @('Critical Rating',6238))) {
        $sum = 0
        foreach ($piece in $details) {
            foreach ($value in [regex]::Matches($piece.detail,('(?m)^' + [regex]::Escape($rating[0]) + ':\s*\+(\d+)'))) { $sum += [int]$value.Groups[1].Value }
        }
        if ($sum -ne $rating[1]) { throw "Equipped GUI item details total $($rating[0])=$sum; expected $($rating[1])." }
    }
    $script:snapshots.build_choices_applied = $applied
    Show-EndOfReply $applied
    Save-AlfeCase 'build-choices-applied'
    $callsAfterChoices = @((Get-FixtureState).requests).Count
    if ($callsAfterChoices -ne $callsBefore) { throw "Local build choices contacted the model: request delta $($callsAfterChoices - $callsBefore)." }
    Press-AlfeKey 0x1B
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.opened } 'inspect Watchman equipment'
    Invoke-PointerClick $window 988 398
    $inspected = Read-AlfeInspection
    Assert-BuildGearUnchanged $applied $inspected 'home item inspection'
    [SwtorMeasureWindow]::Move($window,988,398)
    Start-Sleep -Milliseconds 500
    Save-SmokeScreenshot $process '-build-choices-item'
    Invoke-PointerClick $window 145 705
    # Deliberately forecast different equipment/buffs so an accidental apply cannot
    # pass just because the forecast matches the already-equipped character.
    $null = Set-AlfeDraft 'Только посмотреть Watchman, ГКД 1,4, без аугов, Zeal, жёлтый стим, без запаса, баланс, обычный шлем'
    Invoke-PointerClick $window 1266 610
    $preview = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object role -eq 'user')[-1].text -match 'Только посмотреть' -and @($s.pages.alfe.messages)[-1].role -ne 'user' } 'explicit complete preview'
    Assert-BuildGearUnchanged $applied $preview 'preview only'
    $previewAnswer = Read-StoredAnswer $chatId
    if ($previewAnswer -notmatch 'Аугментов: 0' -or $previewAnswer -notmatch 'Zeal' -or $previewAnswer -notmatch 'Proficient') { throw 'Preview did not calculate the explicitly changed augments, guild bonus and stim.' }
    $script:snapshots.build_choices_preview = $preview
    Show-EndOfReply $preview
    Save-AlfeCase 'build-choices-preview'
    $script:snapshots.build_choices_requests = [ordered]@{ before = $callsBefore; after_local_choices = $callsAfterChoices; local_delta = $callsAfterChoices - $callsBefore; after_explicit_preview = @((Get-FixtureState).requests).Count }
    $script:checks.Add('Watchman real label-bound pointer choices, pending restart, disabled historical tag, 2916/2376/+194/6238, fourteen installed rating-318 augments, unchanged gear until final strategy and during preview, zero local HTTP request delta')

    $null = Set-AlfeDraft 'Собери сина танка, без аугов, без гильдбафа'
    Invoke-PointerClick $window 1266 610
    $tank = Click-BuildChoice 'Подбери сам'
    $activeStims = @($tank.pages.buffs | Where-Object { $_.active -and $_.label -like '*Stim*' })
    if ($activeStims.Count -ne 1 -or $activeStims[0].label -notlike '*Fortitude*' -or
        (Read-StoredAnswer $chatId) -notmatch 'Стим: Fortitude — синий') {
        throw 'The automatic stim choice did not equip and report the tank stim.'
    }
    $script:checks.Add('Automatic stim tag equips Fortitude for Darkness and reports the equipped stim in Russian')

    $null = Set-AlfeDraft 'Собери Lightning, ГКД 1,3, 318 ауги, без гильдбафа, жёлтый стим, без запаса, обычный шлем'
    Invoke-PointerClick $window 1266 610
    $lightning = Get-ActiveBuildQuestion
    Assert-BuildGearUnchanged $tank $lightning 'unanswered Lightning combat state'
    $combatOptions = @($lightning.pages.alfe.messages | Where-Object choices_active)[0].options
    foreach ($option in @('Без боевых бафов', '5 стаков спека', '5 стаков + Polarity Shift/Mental Alacrity')) {
        if (@($combatOptions) -cnotcontains $option) { throw "Missing Lightning combat choice $option." }
    }
    $lightningComparison = Click-BuildChoice '5 стаков + Polarity Shift/Mental Alacrity'
    Assert-BuildGearUnchanged $tank $lightningComparison 'Lightning combat comparison'
    $lightningApplied = Click-BuildChoice 'Баланс'
    $lightningAnswer = Read-StoredAnswer $chatId
    if ($lightningApplied.accuracy -ne 2910 -or $lightningAnswer -notmatch '3834' -or
        $lightningAnswer -notmatch '5159' -or $lightningAnswer -notmatch '1,1') {
        throw 'Lightning must meet its sustained and burst GCD floors using the equipped 3834-alacrity build.'
    }
    $script:snapshots.lightning_choices_applied = $lightningApplied
    Show-EndOfReply $lightningApplied
    Save-AlfeCase 'lightning-choices-applied'
    $script:checks.Add('Lightning combat-state tags choose five stacks plus Polarity Shift, preserve gear until final strategy, and equip 2910/3834/5159 without Zeal')
}
