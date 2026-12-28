namespace Aetheryte.Windows;

/// <summary>
/// Which login page messages the host acts on. A page that navigates away or crashes takes its
/// login with it at once, so a sign-in that finishes before the next ready cannot launch the game.
/// </summary>
internal sealed class PageGate(LaunchController controller)
{
    public bool Ready { get; private set; }

    /// <summary>The page said ready with reCAPTCHA loaded; before ready it is still loading.</summary>
    public bool RecaptchaLoaded { get; private set; }

    /// <summary>啟動遊戲 is pressable; bad fields are the page's to point out, not a reason to disable.</summary>
    public bool CanLaunch => Ready && RecaptchaLoaded;

    /// <summary>Changes whenever a page ends or starts; replies meant for an earlier page are dropped.</summary>
    public int Generation { get; private set; }

    private bool _accountChanged;

    // An install can keep the same page alive. Leave typed fields alone on ordinary retries.
    public bool AccountFillDue(bool changed)
    {
        _accountChanged |= changed;
        if (!_accountChanged || controller.Phase != LaunchPhase.Ready) return false;
        _accountChanged = false;
        return true;
    }

    // Removal clears the picked account even while the page is waiting for an install.
    public bool AccountRemoved(string id, string? selectedId)
    {
        if (id != selectedId) return false;
        _accountChanged = false;
        return true;
    }

    /// <summary>True when a saved password can be read now; otherwise defers it until Ready.</summary>
    public bool PasswordFillNow()
    {
        if (controller.Phase == LaunchPhase.Ready) return true;
        _accountChanged = true;
        return false;
    }

    /// <summary>NavigationStarting or ProcessFailed.</summary>
    public void Gone()
    {
        Ready = false;
        RecaptchaLoaded = false;
        Generation++;
        controller.AbandonLogin();
    }

    /// <summary>The page's ready.</summary>
    public void Fresh(bool recaptchaLoaded = true)
    {
        Ready = true;
        RecaptchaLoaded = recaptchaLoaded;
        Generation++;
        controller.AbandonLogin();
    }

    /// <summary>
    /// The page measures itself before reCAPTCHA lets it say ready, so size counts from any page;
    /// everything else needs a ready page, and login answers the current attempt.
    /// </summary>
    public bool Accepts(string? type, int attempt) => type switch
    {
        "ready" or "size" => true,
        _ when !Ready => false,
        "verifying" or "submit_login" or "submit_error" => controller.IsCurrentAttempt(attempt),
        _ => true,
    };
}
