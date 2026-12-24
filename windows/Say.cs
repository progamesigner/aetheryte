using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Aetheryte.Windows;

/// <summary>
/// Words in XAML by key, as in <c>l:Say.Text="app.settings"</c>. An element keeps its key, so
/// <see cref="Again"/> puts every one into a newly chosen language; they live as long as the window.
/// </summary>
public static partial class Say
{
    private static readonly List<Action> s_said = [];

    public static readonly DependencyProperty TextProperty = Register("Text", (element, text) =>
    {
        switch (element)
        {
            case TextBlock block: block.Text = text; break;
            case MenuFlyoutItem item: item.Text = text; break;
            case SelectorBarItem item: item.Text = text; break;
            case ContentControl control: control.Content = text; break;
        }
    });

    public static readonly DependencyProperty TipProperty = Register("Tip", (element, text) =>
        ToolTipService.SetToolTip(element, text));

    /// <summary>What Narrator calls the element.</summary>
    public static readonly DependencyProperty NameProperty = Register("Name", (element, text) =>
        AutomationProperties.SetName(element, text));

    public static readonly DependencyProperty PlaceholderProperty = Register("Placeholder", (element, text) =>
        ((TextBox)element).PlaceholderText = text);

    /// <summary>The right-hand column of a menu item.</summary>
    public static readonly DependencyProperty AsideProperty = Register("Aside", (element, text) =>
        ((MenuFlyoutItem)element).KeyboardAcceleratorTextOverride = text);

    public static string GetText(DependencyObject element) => (string)element.GetValue(TextProperty);
    public static void SetText(DependencyObject element, string key) => element.SetValue(TextProperty, key);
    public static string GetTip(DependencyObject element) => (string)element.GetValue(TipProperty);
    public static void SetTip(DependencyObject element, string key) => element.SetValue(TipProperty, key);
    public static string GetName(DependencyObject element) => (string)element.GetValue(NameProperty);
    public static void SetName(DependencyObject element, string key) => element.SetValue(NameProperty, key);
    public static string GetPlaceholder(DependencyObject element) => (string)element.GetValue(PlaceholderProperty);
    public static void SetPlaceholder(DependencyObject element, string key) => element.SetValue(PlaceholderProperty, key);
    public static string GetAside(DependencyObject element) => (string)element.GetValue(AsideProperty);
    public static void SetAside(DependencyObject element, string key) => element.SetValue(AsideProperty, key);

    internal static void Again()
    {
        foreach (var say in s_said) say();
    }

    private static DependencyProperty Register(string name, Action<DependencyObject, string> show) =>
        DependencyProperty.RegisterAttached(name, typeof(string), typeof(Say), new PropertyMetadata(null, (element, args) =>
        {
            if (args.NewValue is not string key) return;
            void Put() => show(element, Words.T(key));
            s_said.Add(Put);
            Put();
        }));
}
